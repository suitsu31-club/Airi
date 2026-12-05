//! `RoleService`: roles, permissions and grants.
//!
//! Every input carries the guard its handler proved. Rules that depend on
//! more than the guard are checked here:
//!
//! - only root grants, revokes or re-windows root and secret, which go to
//!   members only and never carry a validity window;
//! - root never loses its last active holder;
//! - a maintainer (a group guard that held only through its group
//!   permission) grants, or changes the window of, only group roles whose
//!   permissions they hold over the group; revoking needs no such check, so
//!   a maintainer may remove themself or the maintainers of a subgroup;
//! - built-in roles can't be edited or deleted.
//!
//! Every write that can change a check runs as a [`RoleFlow`], so the
//! permission cache of everyone it touches is dropped after it commits.
//! Events are published after the commit.

use crate::entities::db::access_rule::AccessRuleRoleEntity;
use crate::entities::db::grant::{
    DeleteGroupGrant, DeleteOrganizationGrant, FindGroupGrant, FindOrganizationGrant,
    GroupGrantRow, GroupGrantsOfRole, GroupRoleGrantEntity, InsertGroupGrant,
    InsertOrganizationGrant, ListGroupGrants as ListGroupGrantRows,
    ListOrganizationGrants as ListOrganizationGrantRows, ListSubjectOrganizationGrants,
    NamedGroupGrantRow, NamedOrganizationGrantRow, OrganizationGrantsOfRole,
    OrganizationRoleGrantEntity, SetGroupGrantWindow as SetGroupGrantWindowRow,
    SetOrganizationGrantWindow as SetOrganizationGrantWindowRow,
};
use crate::entities::db::group::{GroupEntity, GroupId, SubjectsInSubtree};
use crate::entities::db::group_membership::GroupMembershipEntity;
use crate::entities::db::lock::{AdvisoryXactLock, ROOT_HOLDERS_LOCK};
use crate::entities::db::member::{MemberEntity, MemberId};
use crate::entities::db::permission::{ListPermissions as ListPermissionRows, Scope};
use crate::entities::db::role::{
    AllRolePermissions, DeleteCustomRole, DeleteRolePermissions, FindRole, InsertCustomRole,
    InsertRolePermissions, ListRoles as ListRoleRows, PermissionsOfRole, RoleEntity, RoleHolders,
    RoleId, RoleKind, RolePermissionEntity, UpdateCustomRole,
};
use crate::entities::db::root_holders::OtherActiveRootHolders;
use crate::entities::db::service_account::ServiceAccountEntity;
use crate::entities::db::subject::{
    SubjectEntity, SubjectId, SubjectIsActive, SubjectKind, subject_id, subject_kind, subject_of,
};
use crate::entities::redis::authz::SubjectAuthz;
use crate::events::RemovalReason;
use crate::events::grant::{GrantAdded, GrantChanged, GrantHolder, GrantRemoved};
use crate::permissions::{ReadGroup, ReadRoles, WriteGrants, WriteGroupGrants, WriteRoles};
use crate::services::access::{
    Allowed, GroupObject, GroupSubjectObject, Guard, HolderObject, OrgOrGroup, SelfOr,
    SubjectObject, via_organization,
};
use crate::services::authz_cache::{AuthzReport, MembershipDb, committed, rollback};
use crate::services::page::{Page, PageRequest};
use crate::services::resolver::PermissionResolver;
use crate::services::window::Window;
use crate::utils::time::utc;
use anyhow::anyhow;
use base::Error;
use kanau::processor::Processor;
use rebac::{Organization, Subject};
use sqlx::Postgres;
use std::collections::{BTreeSet, HashMap};
use std::convert::Infallible;
use std::time::SystemTime;
use time::PrimitiveDateTime;
use unicode_normalization::is_nfc;
use uuid::Uuid;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::tx_effect;
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::{DeniedReason, Proven, PureVerifier, ValidateError};

/// Roles, permissions and grants.
#[derive(Clone)]
pub struct RoleService {
    db: MembershipDb,
    publisher: Publisher,
    resolver: PermissionResolver,
}

impl RoleService {
    pub const fn new(db: MembershipDb, publisher: Publisher, resolver: PermissionResolver) -> Self {
        Self {
            db,
            publisher,
            resolver,
        }
    }
}

/// The role name breaks [`is_role_name`].
pub static INVALID_ROLE_NAME: DeniedReason =
    DeniedReason("role name must be 1-128 characters in NFC");

/// A role name: 1–128 characters, NFC.
pub fn is_role_name(text: &str) -> bool {
    (1..=128).contains(&text.chars().count()) && is_nfc(text)
}

/// Evidence that a role name passed [`is_role_name`].
#[derive(Debug)]
pub struct ValidRoleName(());

fn check_role_name(text: &str) -> Result<ValidRoleName, ValidateError<Infallible>> {
    if is_role_name(text) {
        Ok(ValidRoleName(()))
    } else {
        Err(ValidateError::Deny(INVALID_ROLE_NAME))
    }
}

/// The check for role names.
pub static VALID_ROLE_NAME: PureVerifier<String, ValidRoleName, str> =
    PureVerifier::new(check_role_name);

/// The caller may read roles, permissions and grants.
pub type ReadRolesGuard = Guard<Organization, Allowed<ReadRoles, Organization>>;
/// The caller may create, edit and delete roles.
pub type WriteRolesGuard = Guard<Organization, Allowed<WriteRoles, Organization>>;
/// The caller may grant organization roles to the holder.
pub type OrganizationGrantGuard = Guard<HolderObject, Allowed<WriteGrants, HolderObject>>;
/// The caller may grant group roles to the subject in the group: as an
/// identity admin, or as a maintainer of the group.
pub type GroupGrantGuard =
    Guard<GroupSubjectObject, OrgOrGroup<WriteGrants, WriteGroupGrants, GroupSubjectObject>>;

/// A permission, as code declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionView {
    pub name: String,
    pub scope: rebac::Scope,
    pub access: rebac::Access,
    pub description: String,
}

/// A role and the names of its permissions (sorted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleView {
    pub id: RoleId,
    pub kind: RoleKind,
    pub scope: rebac::Scope,
    pub name: String,
    pub description: String,
    pub permissions: Vec<String>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub updated_at: PrimitiveDateTime,
}

impl RoleView {
    fn new(role: RoleEntity, mut permissions: Vec<String>) -> Self {
        permissions.sort_unstable();
        Self {
            id: role.id,
            kind: role.kind,
            scope: role.scope.into(),
            name: role.name,
            description: role.description,
            permissions,
            created_at: role.created_at,
            updated_at: role.updated_at,
        }
    }
}

/// The names that go with an organization grant listed for its subject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrganizationGrantNames {
    pub role_name: String,
    /// The holding group's, when a group holds it.
    pub group_name: Option<String>,
}

/// An organization role held by a subject or a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrganizationGrantView {
    pub id: Uuid,
    pub role_id: RoleId,
    pub holder: HolderObject,
    pub window: Window,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// Set by [`ListSubjectGrants`]; `None` elsewhere.
    pub names: Option<OrganizationGrantNames>,
}

/// The single holder of organization grant `id`.
fn holder(
    id: Uuid,
    subject: Option<SubjectId>,
    kind: Option<SubjectKind>,
    group: Option<GroupId>,
) -> Result<HolderObject, Error> {
    match (subject, kind, group) {
        (Some(subject), Some(kind), None) => Ok(HolderObject::Subject(subject_of(subject, kind))),
        (None, None, Some(group)) => Ok(HolderObject::Group(group)),
        _ => Err(Error::Io(anyhow!("grant {id} has no single holder"))),
    }
}

impl TryFrom<OrganizationRoleGrantEntity> for OrganizationGrantView {
    type Error = Error;

    fn try_from(grant: OrganizationRoleGrantEntity) -> Result<Self, Error> {
        Ok(Self {
            id: grant.id,
            role_id: grant.role_id,
            holder: holder(
                grant.id,
                grant.subject_id,
                grant.subject_kind,
                grant.group_id,
            )?,
            window: Window {
                from: grant.valid_from,
                until: grant.valid_until,
            },
            created_at: grant.created_at,
            names: None,
        })
    }
}

impl TryFrom<NamedOrganizationGrantRow> for OrganizationGrantView {
    type Error = Error;

    fn try_from(row: NamedOrganizationGrantRow) -> Result<Self, Error> {
        Ok(Self {
            id: row.id,
            role_id: row.role_id,
            holder: holder(row.id, row.subject_id, row.subject_kind, row.group_id)?,
            window: Window {
                from: row.valid_from,
                until: row.valid_until,
            },
            created_at: row.created_at,
            names: Some(OrganizationGrantNames {
                role_name: row.role_name,
                group_name: row.group_name,
            }),
        })
    }
}

/// The names that go with a listed group grant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupGrantNames {
    pub role_name: String,
    pub group_name: String,
    /// The subject's; `None` while an invited member hasn't picked them.
    pub username: Option<String>,
    pub display_name: Option<String>,
}

/// A group role held by a direct member of a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupGrantView {
    pub id: Uuid,
    pub role_id: RoleId,
    pub group_id: GroupId,
    pub subject: Subject,
    pub window: Window,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// Set by the listings; `None` in the replies of the writes.
    pub names: Option<GroupGrantNames>,
}

impl GroupGrantView {
    fn new(grant: GroupRoleGrantEntity, subject: Subject) -> Self {
        Self {
            id: grant.id,
            role_id: grant.role_id,
            group_id: grant.group_id,
            subject,
            window: Window {
                from: grant.valid_from,
                until: grant.valid_until,
            },
            created_at: grant.created_at,
            names: None,
        }
    }
}

impl From<GroupGrantRow> for GroupGrantView {
    fn from(row: GroupGrantRow) -> Self {
        Self {
            id: row.id,
            role_id: row.role_id,
            group_id: row.group_id,
            subject: subject_of(row.subject_id, row.subject_kind),
            window: Window {
                from: row.valid_from,
                until: row.valid_until,
            },
            created_at: row.created_at,
            names: None,
        }
    }
}

impl From<NamedGroupGrantRow> for GroupGrantView {
    fn from(row: NamedGroupGrantRow) -> Self {
        Self {
            id: row.id,
            role_id: row.role_id,
            group_id: row.group_id,
            subject: subject_of(row.subject_id, row.subject_kind),
            window: Window {
                from: row.valid_from,
                until: row.valid_until,
            },
            created_at: row.created_at,
            names: Some(GroupGrantNames {
                role_name: row.role_name,
                group_name: row.group_name,
                username: row.username,
                display_name: row.display_name,
            }),
        }
    }
}

/// A subject's grants, with names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubjectGrantsView {
    /// Granted to it, or to a group it counts as a member of now.
    pub organization: Vec<OrganizationGrantView>,
    /// Its group grants, whatever their windows.
    pub group: Vec<GroupGrantView>,
}

/// The group permissions a subject holds over `anchor` and every group under
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupPermissionsView {
    pub anchor: GroupId,
    pub permissions: Vec<String>,
}

/// What a subject may do now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectivePermissionsView {
    pub active: bool,
    pub root: bool,
    pub secret: bool,
    /// Sorted.
    pub organization: Vec<String>,
    pub group: Vec<GroupPermissionsView>,
}

impl From<SubjectAuthz> for EffectivePermissionsView {
    fn from(authz: SubjectAuthz) -> Self {
        Self {
            active: authz.active,
            root: authz.root,
            secret: authz.secret,
            organization: authz.organization,
            group: authz
                .group
                .into_iter()
                .map(|entry| GroupPermissionsView {
                    anchor: GroupId(entry.anchor),
                    permissions: entry.permissions,
                })
                .collect(),
        }
    }
}

/// Every permission.
pub struct ListPermissions {
    pub guard: ReadRolesGuard,
}

/// Every role, by name.
pub struct ListRoles {
    pub guard: ReadRolesGuard,
}

/// One role; `NotFound` if it doesn't exist.
pub struct GetRole {
    pub guard: ReadRolesGuard,
    pub role: RoleId,
}

/// Create a custom role of `scope` holding `permissions`. A name taken, an
/// unknown permission or one of another scope is `InvalidInput`.
pub struct CreateRole {
    pub guard: WriteRolesGuard,
    pub scope: rebac::Scope,
    pub name: Proven<String, ValidRoleName>,
    pub description: String,
    pub permissions: Vec<String>,
}

/// Replace a custom role's name, description and permissions. Built-in
/// roles are `InvalidInput`.
pub struct UpdateRole {
    pub guard: WriteRolesGuard,
    pub role: RoleId,
    pub name: Proven<String, ValidRoleName>,
    pub description: String,
    pub permissions: Vec<String>,
}

/// Delete a custom role and every grant of it. Built-in roles are
/// `InvalidInput`.
pub struct DeleteRole {
    pub guard: WriteRolesGuard,
    pub role: RoleId,
}

/// Grant an organization role to the guard's holder for `window`.
pub struct GrantOrganizationRole {
    pub guard: OrganizationGrantGuard,
    pub role: RoleId,
    pub window: Window,
}

/// Change the window of the guard's holder's grant of `role`.
pub struct SetOrganizationGrantWindow {
    pub guard: OrganizationGrantGuard,
    pub role: RoleId,
    pub window: Window,
}

/// Take an organization role from the guard's holder.
pub struct RevokeOrganizationRole {
    pub guard: OrganizationGrantGuard,
    pub role: RoleId,
}

/// Grant a group role to the guard's subject in the guard's group, which it
/// must be a direct member of.
pub struct GrantGroupRole {
    pub guard: GroupGrantGuard,
    pub role: RoleId,
    pub window: Window,
}

/// Change the window of the guard's subject's grant of `role` in the
/// guard's group. A maintainer needs every permission of the role, as for
/// [`GrantGroupRole`].
pub struct SetGroupGrantWindow {
    pub guard: GroupGrantGuard,
    pub role: RoleId,
    pub window: Window,
}

/// Take a group role from the guard's subject in the guard's group.
pub struct RevokeGroupRole {
    pub guard: GroupGrantGuard,
    pub role: RoleId,
}

/// One page of organization grants, newest first, optionally only of `role`
/// or of `holder`.
pub struct ListOrganizationGrants {
    pub guard: ReadRolesGuard,
    pub role: Option<RoleId>,
    pub holder: Option<HolderObject>,
    pub page: PageRequest,
}

/// Where [`ListGroupGrants`] lists, and the guard for it.
pub enum GroupGrantsGuard {
    /// The grants in one group: an identity admin, or a reader of the group.
    Group(Guard<GroupObject, OrgOrGroup<ReadRoles, ReadGroup, GroupObject>>),
    /// The grants in every group.
    Organization(ReadRolesGuard),
}

/// One page of group grants, newest first, optionally only of `subject`.
pub struct ListGroupGrants {
    pub guard: GroupGrantsGuard,
    pub subject: Option<Subject>,
    pub page: PageRequest,
}

/// What the guard's subject may do now.
pub struct GetEffectivePermissions {
    pub guard: Guard<SubjectObject, SelfOr<ReadRoles, SubjectObject>>,
}

/// The guard's subject's grants with names: organization grants held
/// directly or through a group it counts as a member of now, and its group
/// grants, whatever their windows.
pub struct ListSubjectGrants {
    pub guard: Guard<SubjectObject, SelfOr<ReadRoles, SubjectObject>>,
}

/// The caller may grant group roles in the group: `membership.grants.write`,
/// or `membership.group.grants.write` there.
pub type GrantableRolesGuard =
    Guard<GroupObject, OrgOrGroup<WriteGrants, WriteGroupGrants, GroupObject>>;

/// The group-scoped roles, which may be granted in the guard's group.
pub struct ListGrantableGroupRoles {
    pub guard: GrantableRolesGuard,
}

impl Processor<ListPermissions> for RoleService {
    type Output = Vec<PermissionView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: ListPermissions) -> Result<Vec<PermissionView>, Error> {
        let rows = self.db.process(ListPermissionRows).await?;
        Ok(rows
            .into_iter()
            .map(|row| PermissionView {
                name: row.name.0,
                scope: row.scope.into(),
                access: row.access.into(),
                description: row.description,
            })
            .collect())
    }
}

impl Processor<ListRoles> for RoleService {
    type Output = Vec<RoleView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: ListRoles) -> Result<Vec<RoleView>, Error> {
        self.roles_where(|_| true).await
    }
}

impl Processor<ListGrantableGroupRoles> for RoleService {
    type Output = Vec<RoleView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: ListGrantableGroupRoles) -> Result<Vec<RoleView>, Error> {
        self.roles_where(|role| role.scope == Scope::Group).await
    }
}

impl Processor<GetRole> for RoleService {
    type Output = RoleView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: GetRole) -> Result<RoleView, Error> {
        let role = self.role(input.role).await?;
        let permissions = self.role_permissions(input.role).await?;
        Ok(RoleView::new(role, permissions))
    }
}

impl Processor<CreateRole> for RoleService {
    type Output = RoleView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CreateRole) -> Result<RoleView, Error> {
        self.transact(CreateRoleOp {
            id: RoleId::generate(),
            scope: input.scope.into(),
            name: input.name.subject().clone(),
            description: input.description,
            permissions: input.permissions,
        })
        .await
    }
}

impl Processor<UpdateRole> for RoleService {
    type Output = RoleView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: UpdateRole) -> Result<RoleView, Error> {
        let role = self.role(input.role).await?;
        if role.kind != RoleKind::Custom {
            return Err(Error::InvalidInput);
        }
        let (_, now) = now()?;
        self.transact(UpdateRoleOp {
            role: role.id,
            scope: role.scope,
            name: input.name.subject().clone(),
            description: input.description,
            permissions: input.permissions,
            now,
        })
        .await
    }
}

impl Processor<DeleteRole> for RoleService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: DeleteRole) -> Result<(), Error> {
        let role = self.role(input.role).await?;
        if role.kind != RoleKind::Custom {
            return Err(Error::InvalidInput);
        }
        let removed = self.transact(DeleteRoleOp { role: role.id }).await?;
        self.publisher.publish_batch(removed).await?;
        Ok(())
    }
}

impl Processor<GrantOrganizationRole> for RoleService {
    type Output = OrganizationGrantView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: GrantOrganizationRole) -> Result<OrganizationGrantView, Error> {
        let (now, now_utc) = now()?;
        let action = input.guard.subject();
        let holder = action.object;
        let role = self.role(input.role).await?;
        if self.privileged(&role, action.caller.subject(), now).await?
            && (!matches!(holder, HolderObject::Subject(Subject::Member(_)))
                || input.window != Window::default())
        {
            return Err(Error::InvalidInput);
        }
        if role.scope != Scope::Organization {
            return Err(Error::InvalidInput);
        }
        input.window.validate(now_utc)?;
        let (subject_id, subject_kind, group_id) = match holder {
            HolderObject::Subject(subject) => {
                (Some(subject_id(subject)), Some(subject_kind(subject)), None)
            }
            HolderObject::Group(group) => (None, None, Some(group)),
        };
        let grant = self
            .transact(GrantOrganizationOp(InsertOrganizationGrant {
                id: Uuid::now_v7(),
                role: role.id,
                role_kind: role.kind,
                subject_id,
                subject_kind,
                group_id,
                valid_from: input.window.from,
                valid_until: input.window.until,
            }))
            .await?;
        let view = OrganizationGrantView::try_from(grant)?;
        self.publisher
            .publish(GrantAdded {
                grant_id: view.id,
                role_id: view.role_id.0,
                holder: organization_holder(view.holder),
                valid_from_ms: view.window.from_ms(),
                valid_until_ms: view.window.until_ms(),
            })
            .await?;
        Ok(view)
    }
}

impl Processor<SetOrganizationGrantWindow> for RoleService {
    type Output = OrganizationGrantView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(
        &self,
        input: SetOrganizationGrantWindow,
    ) -> Result<OrganizationGrantView, Error> {
        let (now, now_utc) = now()?;
        let action = input.guard.subject();
        let role = self.role(input.role).await?;
        if self.privileged(&role, action.caller.subject(), now).await?
            && input.window != Window::default()
        {
            return Err(Error::InvalidInput);
        }
        input.window.validate(now_utc)?;
        let grant = self
            .transact(SetOrganizationWindowOp {
                role: role.id,
                holder: action.object,
                window: input.window,
            })
            .await?;
        let view = OrganizationGrantView::try_from(grant)?;
        self.publisher
            .publish(GrantChanged {
                grant_id: view.id,
                role_id: view.role_id.0,
                holder: organization_holder(view.holder),
                valid_from_ms: view.window.from_ms(),
                valid_until_ms: view.window.until_ms(),
            })
            .await?;
        Ok(view)
    }
}

impl Processor<RevokeOrganizationRole> for RoleService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RevokeOrganizationRole) -> Result<(), Error> {
        let (now, _) = now()?;
        let action = input.guard.subject();
        let role = self.role(input.role).await?;
        self.privileged(&role, action.caller.subject(), now).await?;
        let grant = self
            .transact(RevokeOrganizationOp {
                role: role.id,
                kind: role.kind,
                holder: action.object,
            })
            .await?;
        self.publisher
            .publish(GrantRemoved {
                grant_id: grant.id,
                role_id: grant.role_id.0,
                holder: organization_holder(action.object),
                reason: RemovalReason::Revoked,
            })
            .await?;
        Ok(())
    }
}

impl Processor<GrantGroupRole> for RoleService {
    type Output = GroupGrantView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: GrantGroupRole) -> Result<GroupGrantView, Error> {
        let (now, now_utc) = now()?;
        let action = input.guard.subject();
        let object = action.object;
        let role = self.role(input.role).await?;
        if role.scope != Scope::Group {
            return Err(Error::InvalidInput);
        }
        input.window.validate(now_utc)?;
        if !via_organization(&input.guard) {
            self.check_maintainer(action.caller.subject(), object.group, role.id, now)
                .await?;
        }
        let grant = self
            .transact(GrantGroupOp(InsertGroupGrant {
                id: Uuid::now_v7(),
                role: role.id,
                group: object.group,
                subject: subject_id(object.subject),
                valid_from: input.window.from,
                valid_until: input.window.until,
            }))
            .await?;
        let view = GroupGrantView::new(grant, object.subject);
        self.publisher
            .publish(GrantAdded {
                grant_id: view.id,
                role_id: view.role_id.0,
                holder: group_holder(object),
                valid_from_ms: view.window.from_ms(),
                valid_until_ms: view.window.until_ms(),
            })
            .await?;
        Ok(view)
    }
}

impl Processor<SetGroupGrantWindow> for RoleService {
    type Output = GroupGrantView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: SetGroupGrantWindow) -> Result<GroupGrantView, Error> {
        let (now, now_utc) = now()?;
        let action = input.guard.subject();
        let object = action.object;
        input.window.validate(now_utc)?;
        // A new window re-grants the role: the maintainer rule applies.
        if !via_organization(&input.guard) {
            self.check_maintainer(action.caller.subject(), object.group, input.role, now)
                .await?;
        }
        let grant = self
            .transact(SetGroupWindowOp {
                role: input.role,
                object,
                window: input.window,
            })
            .await?;
        let view = GroupGrantView::new(grant, object.subject);
        self.publisher
            .publish(GrantChanged {
                grant_id: view.id,
                role_id: view.role_id.0,
                holder: group_holder(object),
                valid_from_ms: view.window.from_ms(),
                valid_until_ms: view.window.until_ms(),
            })
            .await?;
        Ok(view)
    }
}

impl Processor<RevokeGroupRole> for RoleService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RevokeGroupRole) -> Result<(), Error> {
        let object = input.guard.subject().object;
        let grant = self
            .transact(RevokeGroupOp {
                role: input.role,
                object,
            })
            .await?;
        self.publisher
            .publish(GrantRemoved {
                grant_id: grant.id,
                role_id: grant.role_id.0,
                holder: group_holder(object),
                reason: RemovalReason::Revoked,
            })
            .await?;
        Ok(())
    }
}

impl Processor<ListOrganizationGrants> for RoleService {
    type Output = Page<OrganizationGrantView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(
        &self,
        input: ListOrganizationGrants,
    ) -> Result<Page<OrganizationGrantView>, Error> {
        let (subject, group) = match input.holder {
            Some(HolderObject::Subject(subject)) => (Some(subject_id(subject)), None),
            Some(HolderObject::Group(group)) => (None, Some(group)),
            None => (None, None),
        };
        let rows = self
            .db
            .process(ListOrganizationGrantRows {
                role: input.role,
                subject_id: subject,
                group_id: group,
                before: input.page.after,
                limit: input.page.limit(),
            })
            .await?;
        let page = Page::from_rows(&input.page, rows, |row| row.id);
        let items = page
            .items
            .into_iter()
            .map(OrganizationGrantView::try_from)
            .collect::<Result<_, _>>()?;
        Ok(Page {
            items,
            next: page.next,
        })
    }
}

impl Processor<ListGroupGrants> for RoleService {
    type Output = Page<GroupGrantView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListGroupGrants) -> Result<Page<GroupGrantView>, Error> {
        let group = match &input.guard {
            GroupGrantsGuard::Group(guard) => Some(guard.subject().object.0),
            GroupGrantsGuard::Organization(_) => None,
        };
        let rows = self
            .db
            .process(ListGroupGrantRows {
                group,
                subject: input.subject.map(subject_id),
                before: input.page.after,
                limit: input.page.limit(),
            })
            .await?;
        Ok(Page::from_rows(&input.page, rows, |row| row.id).map(GroupGrantView::from))
    }
}

impl Processor<GetEffectivePermissions> for RoleService {
    type Output = EffectivePermissionsView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(
        &self,
        input: GetEffectivePermissions,
    ) -> Result<EffectivePermissionsView, Error> {
        let SubjectObject(subject) = input.guard.subject().object;
        let authz = self.resolver.authz(subject, SystemTime::now()).await?;
        Ok(authz.into())
    }
}

impl Processor<ListSubjectGrants> for RoleService {
    type Output = SubjectGrantsView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListSubjectGrants) -> Result<SubjectGrantsView, Error> {
        let SubjectObject(subject) = input.guard.subject().object;
        let id = subject_id(subject);
        let (_, now) = now()?;
        let organization = self
            .db
            .process(ListSubjectOrganizationGrants { subject: id, now })
            .await?
            .into_iter()
            .map(OrganizationGrantView::try_from)
            .collect::<Result<_, _>>()?;
        let group = self
            .db
            .process(ListGroupGrantRows {
                group: None,
                subject: Some(id),
                before: None,
                limit: i64::MAX,
            })
            .await?
            .into_iter()
            .map(GroupGrantView::from)
            .collect();
        Ok(SubjectGrantsView {
            organization,
            group,
        })
    }
}

impl RoleService {
    /// Every role `keep` accepts, with its permissions.
    async fn roles_where(
        &self,
        keep: impl Fn(&RoleEntity) -> bool,
    ) -> Result<Vec<RoleView>, Error> {
        let roles = self.db.process(ListRoleRows).await?;
        let mut permissions: HashMap<RoleId, Vec<String>> = HashMap::new();
        for row in self.db.process(AllRolePermissions).await? {
            permissions
                .entry(row.role_id)
                .or_default()
                .push(row.permission_name.0);
        }
        Ok(roles
            .into_iter()
            .filter(|role| keep(role))
            .map(|role| {
                let names = permissions.remove(&role.id).unwrap_or_default();
                RoleView::new(role, names)
            })
            .collect())
    }
}

impl RoleService {
    /// The role `role`; `NotFound` if it doesn't exist.
    async fn role(&self, role: RoleId) -> Result<RoleEntity, Error> {
        self.db
            .process(FindRole { role })
            .await?
            .ok_or(Error::NotFound)
    }

    async fn role_permissions(&self, role: RoleId) -> Result<Vec<String>, Error> {
        let names = self.db.process(PermissionsOfRole { role }).await?;
        Ok(names.into_iter().map(|name| name.0).collect())
    }

    /// Whether `role` is root or secret, which only a root `caller` may
    /// grant, revoke or re-window: `PermissionsDenied` for anyone else.
    async fn privileged(
        &self,
        role: &RoleEntity,
        caller: Subject,
        now: SystemTime,
    ) -> Result<bool, Error> {
        if !matches!(role.kind, RoleKind::Root | RoleKind::Secret) {
            return Ok(false);
        }
        if self.resolver.authz(caller, now).await?.root {
            Ok(true)
        } else {
            Err(Error::PermissionsDenied)
        }
    }

    /// A maintainer grants only what they hold over the group: every
    /// permission of `role` must be in a group grant of `caller` anchored at
    /// `group` or above it. `PermissionsDenied` otherwise.
    async fn check_maintainer(
        &self,
        caller: Subject,
        group: GroupId,
        role: RoleId,
        now: SystemTime,
    ) -> Result<(), Error> {
        let wanted = self.db.process(PermissionsOfRole { role }).await?;
        let ancestors = self
            .resolver
            .ancestors(group)
            .await?
            .ok_or(Error::InvalidInput)?;
        let authz = self.resolver.authz(caller, now).await?;
        let held: BTreeSet<&str> = authz
            .group
            .iter()
            .filter(|entry| ancestors.contains(&entry.anchor))
            .flat_map(|entry| entry.permissions.iter().map(String::as_str))
            .collect();
        if wanted.iter().all(|name| held.contains(name.0.as_str())) {
            Ok(())
        } else {
            Err(Error::PermissionsDenied)
        }
    }

    /// Run `op` as one transaction, dropping the caches it reports after the
    /// commit.
    async fn transact<O: RoleOp>(&self, op: O) -> Result<O::Output, Error> {
        committed(self.db.process(Transaction(RoleFlow::Start(op))).await)
    }
}

/// Now, and now in UTC.
fn now() -> Result<(SystemTime, PrimitiveDateTime), Error> {
    let now = SystemTime::now();
    let utc = utc(now).ok_or_else(|| Error::Io(anyhow!("time out of range")))?;
    Ok((now, utc))
}

/// A broken constraint is bad input: a name or grant taken, an unknown
/// permission, role, holder or membership.
fn db_error(error: sqlx::Error) -> Error {
    match &error {
        sqlx::Error::Database(db)
            if db.is_unique_violation()
                || db.is_foreign_key_violation()
                || db.is_check_violation() =>
        {
            Error::InvalidInput
        }
        _ => Error::Database(error),
    }
}

fn organization_holder(holder: HolderObject) -> GrantHolder {
    match holder {
        HolderObject::Subject(subject) => GrantHolder::Subject(subject.into()),
        HolderObject::Group(group) => GrantHolder::Group(group.0),
    }
}

fn group_holder(object: GroupSubjectObject) -> GrantHolder {
    GrantHolder::GroupSubject {
        group: object.group.0,
        subject: object.subject.into(),
    }
}

tx_effect! {
    /// Everything a [`RoleFlow`] touches.
    enum RoleEffect {
        write RoleEntity,
        write RolePermissionEntity,
        write OrganizationRoleGrantEntity,
        write GroupRoleGrantEntity,
        read GroupMembershipEntity,
        read GroupEntity,
        write AccessRuleRoleEntity,
        read SubjectEntity,
        read MemberEntity,
        read ServiceAccountEntity,
    }
}

/// What an operation's transaction gives back: the transaction, and the
/// output with what to drop from the caches, or why it rolls back.
type Ran<'c, O> = (
    Tx<'c, RoleFlow<O>>,
    Result<(<O as RoleOp>::Output, AuthzReport), Error>,
);

/// One write of this service, run in a transaction by [`RoleFlow`].
trait RoleOp: Send + Sized {
    type Output: Send;

    /// Run the queries in order on `tx`; an error rolls back.
    fn run<'c>(self, tx: Tx<'c, RoleFlow<Self>>) -> impl Future<Output = Ran<'c, Self>> + Send;
}

/// The transaction flow of every [`RoleOp`]: run it, then commit with its
/// report or roll back.
enum RoleFlow<O: RoleOp> {
    Start(O),
    End(TxEnd<RoleFlow<O>>),
}

impl<O: RoleOp> From<TxEnd<Self>> for RoleFlow<O> {
    fn from(end: TxEnd<Self>) -> Self {
        Self::End(end)
    }
}

impl<O: RoleOp> TxFlow for RoleFlow<O> {
    type Capability = RoleEffect;
    type Database = Postgres;
    type Commit = O::Output;
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let op = match state {
            Self::Start(op) => op,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let (tx, result) = op.run(tx).await;
        let end = match result {
            Ok((output, report)) => TxEnd::Commit { output, report },
            Err(error) => rollback(error),
        };
        tx.end(Self::End(end)).await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

/// Run `$query` on the transaction `$tx`; on error, return it from the
/// [`RoleOp::run`] as bad input or a database failure ([`db_error`]).
macro_rules! run {
    ($tx:ident, $query:expr) => {{
        let (next, result) = $tx.run($query).await;
        $tx = next;
        match result {
            Ok(value) => value,
            Err(error) => return ($tx, Err(db_error(error))),
        }
    }};
}

/// Fail the [`RoleOp::run`] with `$error`.
macro_rules! fail {
    ($tx:ident, $error:expr) => {
        return ($tx, Err($error))
    };
}

/// The subjects an organization grant to `holder` reaches: the subject, or
/// every member of the group's subtree.
macro_rules! holder_subjects {
    ($tx:ident, $holder:expr) => {
        match $holder {
            HolderObject::Subject(subject) => vec![subject_id(subject)],
            HolderObject::Group(group) => run!($tx, SubjectsInSubtree { group }),
        }
    };
}

struct CreateRoleOp {
    id: RoleId,
    scope: Scope,
    name: String,
    description: String,
    permissions: Vec<String>,
}

impl RoleOp for CreateRoleOp {
    type Output = RoleView;

    async fn run<'c>(self, mut tx: Tx<'c, RoleFlow<Self>>) -> Ran<'c, Self> {
        let role = run!(
            tx,
            InsertCustomRole {
                id: self.id,
                scope: self.scope,
                name: self.name,
                description: self.description,
            }
        );
        run!(
            tx,
            InsertRolePermissions {
                role: role.id,
                scope: role.scope,
                role_kind: role.kind,
                names: self.permissions.clone(),
            }
        );
        // Nobody holds it yet.
        let view = RoleView::new(role, self.permissions);
        (tx, Ok((view, AuthzReport::default())))
    }
}

struct UpdateRoleOp {
    role: RoleId,
    scope: Scope,
    name: String,
    description: String,
    permissions: Vec<String>,
    now: PrimitiveDateTime,
}

impl RoleOp for UpdateRoleOp {
    type Output = RoleView;

    async fn run<'c>(self, mut tx: Tx<'c, RoleFlow<Self>>) -> Ran<'c, Self> {
        let role = run!(
            tx,
            UpdateCustomRole {
                role: self.role,
                name: self.name,
                description: self.description,
                now: self.now,
            }
        );
        let Some(role) = role else {
            fail!(tx, Error::NotFound);
        };
        run!(tx, DeleteRolePermissions { role: role.id });
        run!(
            tx,
            InsertRolePermissions {
                role: role.id,
                scope: self.scope,
                role_kind: RoleKind::Custom,
                names: self.permissions.clone(),
            }
        );
        let subjects = run!(tx, RoleHolders { role: role.id });
        let report = AuthzReport {
            subjects,
            groups: Vec::new(),
            resources: Vec::new(),
        };
        (tx, Ok((RoleView::new(role, self.permissions), report)))
    }
}

struct DeleteRoleOp {
    role: RoleId,
}

impl RoleOp for DeleteRoleOp {
    /// One event per grant the role took with it.
    type Output = Vec<GrantRemoved>;

    async fn run<'c>(self, mut tx: Tx<'c, RoleFlow<Self>>) -> Ran<'c, Self> {
        let organization = run!(tx, OrganizationGrantsOfRole { role: self.role });
        let group = run!(tx, GroupGrantsOfRole { role: self.role });
        let subjects = run!(tx, RoleHolders { role: self.role });
        if run!(tx, DeleteCustomRole { role: self.role }) == 0 {
            fail!(tx, Error::NotFound);
        }
        let mut removed = Vec::with_capacity(organization.len().saturating_add(group.len()));
        for grant in organization {
            let grant = match OrganizationGrantView::try_from(grant) {
                Ok(grant) => grant,
                Err(error) => fail!(tx, error),
            };
            removed.push(GrantRemoved {
                grant_id: grant.id,
                role_id: grant.role_id.0,
                holder: organization_holder(grant.holder),
                reason: RemovalReason::RoleDeleted,
            });
        }
        for grant in group.into_iter().map(GroupGrantView::from) {
            removed.push(GrantRemoved {
                grant_id: grant.id,
                role_id: grant.role_id.0,
                holder: group_holder(GroupSubjectObject {
                    group: grant.group_id,
                    subject: grant.subject,
                }),
                reason: RemovalReason::RoleDeleted,
            });
        }
        let report = AuthzReport {
            subjects,
            groups: Vec::new(),
            resources: Vec::new(),
        };
        (tx, Ok((removed, report)))
    }
}

struct GrantOrganizationOp(InsertOrganizationGrant);

impl RoleOp for GrantOrganizationOp {
    type Output = OrganizationRoleGrantEntity;

    async fn run<'c>(self, mut tx: Tx<'c, RoleFlow<Self>>) -> Ran<'c, Self> {
        let grant = run!(tx, self.0);
        let subjects = match grant.group_id {
            Some(group) => run!(tx, SubjectsInSubtree { group }),
            None => grant.subject_id.into_iter().collect(),
        };
        let report = AuthzReport {
            subjects,
            groups: Vec::new(),
            resources: Vec::new(),
        };
        (tx, Ok((grant, report)))
    }
}

/// The holder's columns for [`FindOrganizationGrant`].
fn find_organization_grant(role: RoleId, holder: HolderObject) -> FindOrganizationGrant {
    let (subject_id, group_id) = match holder {
        HolderObject::Subject(subject) => (Some(subject_id(subject)), None),
        HolderObject::Group(group) => (None, Some(group)),
    };
    FindOrganizationGrant {
        role,
        subject_id,
        group_id,
    }
}

struct SetOrganizationWindowOp {
    role: RoleId,
    holder: HolderObject,
    window: Window,
}

impl RoleOp for SetOrganizationWindowOp {
    type Output = OrganizationRoleGrantEntity;

    async fn run<'c>(self, mut tx: Tx<'c, RoleFlow<Self>>) -> Ran<'c, Self> {
        let Some(grant) = run!(tx, find_organization_grant(self.role, self.holder)) else {
            fail!(tx, Error::NotFound);
        };
        let grant = run!(
            tx,
            SetOrganizationGrantWindowRow {
                id: grant.id,
                valid_from: self.window.from,
                valid_until: self.window.until,
            }
        );
        let Some(grant) = grant else {
            fail!(tx, Error::NotFound);
        };
        let subjects = holder_subjects!(tx, self.holder);
        let report = AuthzReport {
            subjects,
            groups: Vec::new(),
            resources: Vec::new(),
        };
        (tx, Ok((grant, report)))
    }
}

struct RevokeOrganizationOp {
    role: RoleId,
    kind: RoleKind,
    holder: HolderObject,
}

impl RoleOp for RevokeOrganizationOp {
    type Output = OrganizationRoleGrantEntity;

    async fn run<'c>(self, mut tx: Tx<'c, RoleFlow<Self>>) -> Ran<'c, Self> {
        let root = self.kind == RoleKind::Root;
        if root {
            run!(tx, AdvisoryXactLock(ROOT_HOLDERS_LOCK));
        }
        let Some(grant) = run!(tx, find_organization_grant(self.role, self.holder)) else {
            fail!(tx, Error::NotFound);
        };
        if root
            && let HolderObject::Subject(subject @ Subject::Member(member)) = self.holder
            && run!(tx, SubjectIsActive { subject })
            && run!(
                tx,
                OtherActiveRootHolders {
                    except: MemberId(member),
                }
            ) == 0
        {
            fail!(tx, Error::InvalidInput);
        }
        run!(tx, DeleteOrganizationGrant { id: grant.id });
        let subjects = holder_subjects!(tx, self.holder);
        let report = AuthzReport {
            subjects,
            groups: Vec::new(),
            resources: Vec::new(),
        };
        (tx, Ok((grant, report)))
    }
}

struct GrantGroupOp(InsertGroupGrant);

impl RoleOp for GrantGroupOp {
    type Output = GroupRoleGrantEntity;

    async fn run<'c>(self, mut tx: Tx<'c, RoleFlow<Self>>) -> Ran<'c, Self> {
        let grant = run!(tx, self.0);
        let report = AuthzReport::subject(grant.subject_id);
        (tx, Ok((grant, report)))
    }
}

struct SetGroupWindowOp {
    role: RoleId,
    object: GroupSubjectObject,
    window: Window,
}

impl RoleOp for SetGroupWindowOp {
    type Output = GroupRoleGrantEntity;

    async fn run<'c>(self, mut tx: Tx<'c, RoleFlow<Self>>) -> Ran<'c, Self> {
        let grant = run!(
            tx,
            FindGroupGrant {
                role: self.role,
                group: self.object.group,
                subject: subject_id(self.object.subject),
            }
        );
        let Some(grant) = grant else {
            fail!(tx, Error::NotFound);
        };
        let grant = run!(
            tx,
            SetGroupGrantWindowRow {
                id: grant.id,
                valid_from: self.window.from,
                valid_until: self.window.until,
            }
        );
        let Some(grant) = grant else {
            fail!(tx, Error::NotFound);
        };
        let report = AuthzReport::subject(grant.subject_id);
        (tx, Ok((grant, report)))
    }
}

struct RevokeGroupOp {
    role: RoleId,
    object: GroupSubjectObject,
}

impl RoleOp for RevokeGroupOp {
    type Output = GroupRoleGrantEntity;

    async fn run<'c>(self, mut tx: Tx<'c, RoleFlow<Self>>) -> Ran<'c, Self> {
        let grant = run!(
            tx,
            FindGroupGrant {
                role: self.role,
                group: self.object.group,
                subject: subject_id(self.object.subject),
            }
        );
        let Some(grant) = grant else {
            fail!(tx, Error::NotFound);
        };
        run!(tx, DeleteGroupGrant { id: grant.id });
        let report = AuthzReport::subject(grant.subject_id);
        (tx, Ok((grant, report)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_names() {
        assert!(is_role_name("Auditor"));
        assert!(is_role_name(&"x".repeat(128)));
        assert!(!is_role_name(""));
        assert!(!is_role_name(&"x".repeat(129)));
        assert!(!is_role_name("e\u{301}"));
    }
}
