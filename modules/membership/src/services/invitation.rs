//! `InvitationService`: invitations, and the tree of who invited whom.
//!
//! `@base/site_metadata`'s `site_register_mode` decides which kinds exist
//! ([`kind_allowed`]): `PublicAvailable` both, `OnlyInvited` individual
//! invitations only, `Close` neither. It is checked when an invitation is
//! created, and again whenever one is redeemed.
//!
//! - An **individual** invitation is for one person. Its member is created
//!   with it, `invited`: with the username the inviter may fix (reserving
//!   it), the address the invitation is mailed to ([`InvitationIssued`]) as
//!   its unverified primary address, and the groups and grants the inviter
//!   presets ([`Presets`]), all of it or nothing. The grants count once the
//!   member is active. Redeeming hands the member to the enrolment path,
//!   again and again until it is active; revoking deletes it.
//! - A **public** invitation is a link to share. Each redemption creates an
//!   `invited` member who joins the invitation's group, at most `max_uses`
//!   times, and only while its creator could still let that member in
//!   ([`Authority`]).
//!
//! Every member an invitation creates gets its row in the invitation tree,
//! naming the creator. The member becomes `active` once `auth` enrols its
//! first credential and calls
//! [`ActivateMember`](crate::services::member::ActivateMember); one that
//! never does is deleted by
//! [`PurgeUnenrolledMembers`](crate::hooks::purge::PurgeUnenrolledMembers).
//!
//! Redemption is limited per client address (`@membership/invitation`), and
//! every reason a token is refused looks the same from outside:
//! [`InvitationError::Unavailable`].

use crate::config::InvitationConfig;
use crate::entities::db::contact_address::{
    ContactAddressEntity, ContactAddressId, InsertContactAddress,
};
use crate::entities::db::grant::OrganizationRoleGrantEntity;
use crate::entities::db::group::{GroupEntity, GroupId, OrganizationPermissionsAboveGroup};
use crate::entities::db::group_membership::{GroupMembershipEntity, InsertGroupMembership};
use crate::entities::db::invitation::{
    FindInvitation, FindInvitationByToken, InsertInvitation, InvitationEntity, InvitationListRow,
    ListInvitationsPage, RedeemableInvitation, RevokePublicInvitation, UsePublicInvitation,
};
use crate::entities::db::invitation_tree::{
    DeleteInvitationEdge, InsertInvitationEdge, InvitationEdgeRow, InvitationTreeEntity,
    ListInvitationTreePage,
};
use crate::entities::db::member::{
    FindMember, InsertMember, LockMember, MemberEntity, MemberId, MemberState,
};
use crate::entities::db::role::{RoleId, RolePermissionEntity};
use crate::entities::db::service_account::{FindServiceAccount, ServiceAccountId};
use crate::entities::db::subject::{
    DeleteSubject, InsertSubject, SubjectEntity, SubjectId, SubjectKind, subject_id, subject_of,
};
use crate::entities::redis::authz::SubjectAuthz;
use crate::entities::redis::invitation::attempt_bucket;
use crate::events::EventSubject;
use crate::events::group::GroupMemberAdded;
use crate::events::invitation::InvitationIssued;
use crate::events::member::{MemberCreated, MemberPurged};
use crate::permissions::{ReadMembers, WriteGroupMembers, WriteGroups, WriteMembers};
use crate::services::access::{
    Allowed, GroupObject, GroupSubjectObject, Guard, HolderObject, OrgOrGroup, same_caller,
    via_organization,
};
use crate::services::authz_cache::{AuthzReport, MembershipDb, committed};
use crate::services::group::{AddGroupMember, GroupMemberWrite, GroupService};
use crate::services::member::{bail, conflict_is_invalid, now_utc, try_run};
use crate::services::page::{Page, PageRequest};
use crate::services::resolver::{PermissionResolver, decide};
use crate::services::role::{
    GrantGroupRole, GrantOrganizationRole, GroupGrantGuard, OrganizationGrantGuard, RoleService,
};
use crate::services::window::Window;
use crate::utils::text::{ValidDisplayName, ValidUsername};
use crate::utils::time::unix_ms;
use crate::utils::token::{self, MAX_TOKEN_LEN, TokenHash};
use base::Error;
use base::config::{RegisterMode, SiteMetadataConfig, WebOrigin};
use base::entities::redis::{RedisDb, address_name};
use base::rpc::resource_exhausted;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use rebac::{Caller, Organization, PermissionSpec, Subject, Target};
use sqlx::Postgres;
use std::net::IpAddr;
use std::time::{Duration, SystemTime};
use time::PrimitiveDateTime;
use type_safe_data::mail::EmailAddress;
use uuid::Uuid;
use wakuwaku::entity::ReadWrite;
use wakuwaku::entity::redis::collection::token_bucket_limiter::Admission;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::tx_effect;
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::Proven;

pub use crate::entities::db::invitation::{InvitationId, InvitationKind};

/// Invitations and the invitation tree.
#[derive(Clone)]
pub struct InvitationService {
    db: MembershipDb,
    redis: RedisDb<ReadWrite>,
    publisher: Publisher,
    config: ConfigLoader,
    resolver: PermissionResolver,
    groups: GroupService,
    roles: RoleService,
}

impl InvitationService {
    pub const fn new(
        db: MembershipDb,
        redis: RedisDb<ReadWrite>,
        publisher: Publisher,
        config: ConfigLoader,
        resolver: PermissionResolver,
        groups: GroupService,
        roles: RoleService,
    ) -> Self {
        Self {
            db,
            redis,
            publisher,
            config,
            resolver,
            groups,
            roles,
        }
    }
}

/// Why an invitation operation was refused.
#[derive(Debug, thiserror::Error)]
pub enum InvitationError {
    /// The site's register mode doesn't allow invitations of this kind.
    #[error("the register mode does not allow this kind of invitation")]
    NotAllowed,
    /// No invitation can be redeemed with the token: it is unknown, revoked,
    /// expired, used up or accepted, the register mode doesn't allow its
    /// kind, or its creator may no longer let a new member in. One error for
    /// every case, so a token's state never shows.
    #[error("no invitation can be redeemed with this token")]
    Unavailable,
    /// The client address is out of attempts. `retry_after` is `None` when
    /// waiting won't help.
    #[error("too many attempts from this address")]
    RateLimited { retry_after: Option<Duration> },
    #[error(transparent)]
    Internal(#[from] Error),
}

impl From<sqlx::Error> for InvitationError {
    fn from(error: sqlx::Error) -> Self {
        Self::Internal(error.into())
    }
}

impl From<redis::RedisError> for InvitationError {
    fn from(error: redis::RedisError) -> Self {
        Self::Internal(error.into())
    }
}

impl From<wakuwaku::iggy::error::Error> for InvitationError {
    fn from(error: wakuwaku::iggy::error::Error) -> Self {
        Self::Internal(error.into())
    }
}

impl From<InvitationError> for tonic::Status {
    fn from(error: InvitationError) -> Self {
        match error {
            InvitationError::NotAllowed => tonic::Status::failed_precondition(
                "the register mode does not allow this kind of invitation",
            ),
            InvitationError::Unavailable => tonic::Status::not_found("invitation not found"),
            InvitationError::RateLimited { retry_after } => {
                resource_exhausted("too many attempts", retry_after)
            }
            InvitationError::Internal(error) => error.into(),
        }
    }
}

/// Logs a refusal at `debug` and a failure at `error`: refused tokens are
/// expected, and frequent under attack.
fn logged<T>(result: Result<T, InvitationError>) -> Result<T, InvitationError> {
    match &result {
        Err(InvitationError::Internal(error)) => {
            tracing::error!(%error, "an invitation operation failed");
        }
        Err(refusal) => tracing::debug!(%refusal, "refused an invitation token"),
        Ok(_) => {}
    }
    result
}

/// Whether the register mode `mode` allows invitations of `kind`.
pub const fn kind_allowed(mode: RegisterMode, kind: InvitationKind) -> bool {
    match mode {
        RegisterMode::PublicAvailable => true,
        RegisterMode::OnlyInvited => matches!(kind, InvitationKind::Individual),
        RegisterMode::Close => false,
    }
}

/// The page of the web frontend that accepts the invitation with `token`.
pub fn invitation_link(origin: &WebOrigin, token: &str) -> String {
    format!("{}/invitations/{token}", origin.as_str())
}

/// Where an invitation is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvitationStatus {
    /// It can be redeemed, while the register mode allows its kind.
    Pending,
    /// An individual invitation whose member is no longer `invited`: used.
    Accepted,
    Expired,
    /// A public invitation that was revoked.
    Revoked,
    /// A public invitation that created `max_uses` members.
    UsedUp,
}

/// What an invitation's status depends on.
#[derive(Debug, Clone, Copy)]
struct StatusFacts {
    kind: InvitationKind,
    /// The state of an individual invitation's member.
    member_state: Option<MemberState>,
    max_uses: Option<i32>,
    use_count: i32,
    expires_at: PrimitiveDateTime,
    revoked_at: Option<PrimitiveDateTime>,
}

impl StatusFacts {
    /// The status at `now` (UTC).
    fn status(&self, now: PrimitiveDateTime) -> InvitationStatus {
        if self.revoked_at.is_some() {
            InvitationStatus::Revoked
        } else if self.kind == InvitationKind::Individual
            && self.member_state != Some(MemberState::Invited)
        {
            InvitationStatus::Accepted
        } else if self.expires_at <= now {
            InvitationStatus::Expired
        } else if self.max_uses.is_some_and(|max| self.use_count >= max) {
            InvitationStatus::UsedUp
        } else {
            InvitationStatus::Pending
        }
    }
}

impl From<&RedeemableInvitation> for StatusFacts {
    fn from(invitation: &RedeemableInvitation) -> Self {
        Self {
            kind: invitation.kind,
            member_state: invitation.member_state,
            max_uses: invitation.max_uses,
            use_count: invitation.use_count,
            expires_at: invitation.expires_at,
            revoked_at: invitation.revoked_at,
        }
    }
}

/// How a public invitation's creator may let a new member into its group.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Authority {
    /// Through its organization permissions.
    Organization,
    /// As a maintainer of the group: the group must pass down no
    /// organization permission beyond these, the creator's own.
    Maintainer(Vec<String>),
}

/// What `creator`, whose effective permissions are `authz`, may do for a
/// public invitation to `group`, whose ancestors are `ancestors` (`None`
/// once it is gone): create members, and add them to the group. `None` when
/// it may not, the same rules its guards held under when it created the
/// invitation.
fn authority(
    authz: &SubjectAuthz,
    creator: Subject,
    group: GroupId,
    ancestors: Option<&[Uuid]>,
) -> Option<Authority> {
    let allowed = |permission: &PermissionSpec, target: Target| {
        decide(authz, creator, None, ancestors, permission, target).is_ok()
    };
    let group = Target::Group(group.0);
    if !allowed(&PermissionSpec::of::<WriteMembers>(), Target::Organization) {
        None
    } else if allowed(&PermissionSpec::of::<WriteGroups>(), group) {
        Some(Authority::Organization)
    } else if allowed(&PermissionSpec::of::<WriteGroupMembers>(), group) {
        Some(Authority::Maintainer(authz.organization.clone()))
    } else {
        None
    }
}

/// A missing group or creator is the caller's mistake, not a database
/// failure.
fn missing_is_not_found(error: sqlx::Error) -> Error {
    match &error {
        sqlx::Error::Database(db) if db.is_foreign_key_violation() => Error::NotFound,
        _ => Error::Database(error),
    }
}

/// An invitation, as the directory shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvitationView {
    pub id: InvitationId,
    pub kind: InvitationKind,
    pub status: InvitationStatus,
    /// The member or service account who created it; `None` once purged.
    pub created_by: Option<Subject>,
    /// An individual invitation's member.
    pub member_id: Option<MemberId>,
    /// The group a public invitation's members join.
    pub group_id: Option<GroupId>,
    /// How many members a public invitation may create; `None` for no
    /// limit.
    pub max_uses: Option<u32>,
    /// How many members a public invitation created.
    pub use_count: u32,
    /// UTC.
    pub expires_at: PrimitiveDateTime,
    /// UTC.
    pub revoked_at: Option<PrimitiveDateTime>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

impl InvitationView {
    /// A just-created invitation.
    fn created(invitation: InvitationEntity, creator: Subject, now: PrimitiveDateTime) -> Self {
        let facts = StatusFacts {
            kind: invitation.kind,
            member_state: invitation.member_id.map(|_| MemberState::Invited),
            max_uses: invitation.max_uses,
            use_count: invitation.use_count,
            expires_at: invitation.expires_at,
            revoked_at: invitation.revoked_at,
        };
        Self {
            id: invitation.id,
            kind: invitation.kind,
            status: facts.status(now),
            created_by: Some(creator),
            member_id: invitation.member_id,
            group_id: invitation.group_id,
            max_uses: invitation.max_uses.and_then(|max| u32::try_from(max).ok()),
            use_count: u32::try_from(invitation.use_count).unwrap_or_default(),
            expires_at: invitation.expires_at,
            revoked_at: invitation.revoked_at,
            created_at: invitation.created_at,
        }
    }

    /// A listed invitation, at `now`.
    fn listed(row: InvitationListRow, now: PrimitiveDateTime) -> Self {
        let facts = StatusFacts {
            kind: row.kind,
            member_state: row.member_state,
            max_uses: row.max_uses,
            use_count: row.use_count,
            expires_at: row.expires_at,
            revoked_at: row.revoked_at,
        };
        Self {
            id: row.id,
            kind: row.kind,
            status: facts.status(now),
            created_by: row
                .created_by
                .zip(row.created_by_kind)
                .map(|(id, kind)| subject_of(id, kind)),
            member_id: row.member_id,
            group_id: row.group_id,
            max_uses: row.max_uses.and_then(|max| u32::try_from(max).ok()),
            use_count: u32::try_from(row.use_count).unwrap_or_default(),
            expires_at: row.expires_at,
            revoked_at: row.revoked_at,
            created_at: row.created_at,
        }
    }
}

/// A new invitation, with the one copy of its token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedInvitation {
    pub invitation: InvitationView,
    /// The bearer token. Only its hash is stored, so it can't be shown
    /// again.
    pub token: String,
    /// The page of the web frontend that accepts it.
    pub link: String,
}

/// A row of the invitation tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvitationEdgeView {
    pub id: Uuid,
    /// Who created the invitation; `None` once purged.
    pub inviter: Option<Subject>,
    /// The member it created; `None` once purged.
    pub invitee: Option<MemberId>,
    /// `None` once the invitation is deleted.
    pub invitation_id: Option<InvitationId>,
    /// UTC.
    pub created_at: PrimitiveDateTime,
}

impl From<InvitationEdgeRow> for InvitationEdgeView {
    fn from(row: InvitationEdgeRow) -> Self {
        Self {
            id: row.id,
            inviter: row
                .inviter
                .zip(row.inviter_kind)
                .map(|(id, kind)| subject_of(id, kind)),
            invitee: row.invitee,
            invitation_id: row.invitation_id,
            created_at: row.created_at,
        }
    }
}

/// What the invitation page shows before the visitor accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvitationPreview {
    pub kind: InvitationKind,
    /// The display name of who created it; `None` once purged.
    pub inviter_name: Option<String>,
    /// The name of a public invitation's group.
    pub group_name: Option<String>,
    /// The username an individual invitation fixed.
    pub username: Option<String>,
    /// The display name an individual invitation set.
    pub display_name: Option<String>,
    /// UTC.
    pub expires_at: PrimitiveDateTime,
}

/// The `invited` member a redemption hands to the enrolment path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redeemed {
    pub member: MemberId,
    /// The username the invitation fixed; when `None`, the invitee picks
    /// one.
    pub username: Option<String>,
    /// The display name the invitation set, which the invitee may change.
    pub display_name: Option<String>,
}

/// The caller may create members: `membership.members.write`.
pub type CreateGuard = Guard<Organization, Allowed<WriteMembers, Organization>>;
/// The caller may add members to the group: `membership.groups.write`, or
/// `membership.group.members.write` there.
pub type InviteToGroup = OrgOrGroup<WriteGroups, WriteGroupMembers, GroupObject>;

/// Create an individual invitation and its `invited` member, with the
/// groups and grants of `presets`: all of it, or nothing. A taken username,
/// an `expires_at` that isn't in the future, or a preset guard of another
/// caller or for another subject is `InvalidInput`;
/// [`InvitationError::NotAllowed`] under `RegisterMode::Close`.
#[derive(Debug)]
pub struct CreateIndividualInvitation {
    pub guard: CreateGuard,
    /// The ID the member gets, fresh ([`MemberId::generate`]): the presets'
    /// guards name it.
    pub member: MemberId,
    /// Where the invitation is mailed; it becomes the member's unverified
    /// primary address.
    pub email: Option<EmailAddress>,
    /// Fixes the member's username, which reserves it.
    pub username: Option<Proven<String, ValidUsername>>,
    /// A display name the invitee may change.
    pub display_name: Option<Proven<String, ValidDisplayName>>,
    /// The groups and grants the member starts with.
    pub presets: Presets,
    /// UTC.
    pub expires_at: PrimitiveDateTime,
}

/// The groups and grants an individual invitation's member starts with.
/// Each is checked and applied as the operation it stands for, in this
/// order, so a group grant needs its group among `memberships`. The first
/// that fails withdraws the invitation, and its error is returned.
#[derive(Debug, Default)]
pub struct Presets {
    /// As [`AddGroupMember`] adds them.
    pub memberships: Vec<PresetMembership>,
    /// As [`GrantGroupRole`] grants them.
    pub group_grants: Vec<PresetGroupGrant>,
    /// As [`GrantOrganizationRole`] grants them.
    pub organization_grants: Vec<PresetOrganizationGrant>,
}

impl Presets {
    /// Every guard comes from `caller` and names the member `member`;
    /// `InvalidInput` otherwise.
    fn check(&self, caller: &Caller, member: MemberId) -> Result<(), Error> {
        let member = Subject::Member(member.0);
        let memberships = self.memberships.iter().map(|preset| {
            let action = preset.guard.subject();
            (&action.caller, action.object.subject == member)
        });
        let group_grants = self.group_grants.iter().map(|preset| {
            let action = preset.guard.subject();
            (&action.caller, action.object.subject == member)
        });
        let organization_grants = self.organization_grants.iter().map(|preset| {
            let action = preset.guard.subject();
            (
                &action.caller,
                action.object == HolderObject::Subject(member),
            )
        });
        for (by, names_member) in memberships.chain(group_grants).chain(organization_grants) {
            same_caller(caller, by)?;
            if !names_member {
                return Err(Error::InvalidInput);
            }
        }
        Ok(())
    }
}

/// A group the member joins, within `window`.
#[derive(Debug)]
pub struct PresetMembership {
    pub guard: Guard<GroupSubjectObject, GroupMemberWrite>,
    pub window: Window,
}

/// A group role the member gets in the guard's group, within `window`.
#[derive(Debug)]
pub struct PresetGroupGrant {
    pub guard: GroupGrantGuard,
    pub role: RoleId,
    pub window: Window,
}

/// An organization role the member gets, within `window`.
#[derive(Debug)]
pub struct PresetOrganizationGrant {
    pub guard: OrganizationGrantGuard,
    pub role: RoleId,
    pub window: Window,
}

/// Create a public invitation to a group. Both guards come from the same
/// caller. A maintainer who lacks an organization permission the group
/// passes down is `PermissionsDenied`; an unknown group `NotFound`; a
/// `max_uses` of `0`, or an `expires_at` that isn't in the future,
/// `InvalidInput`; [`InvitationError::NotAllowed`] unless the register mode
/// is `PublicAvailable`.
#[derive(Debug)]
pub struct CreatePublicInvitation {
    pub guard: CreateGuard,
    /// The group its members join.
    pub group: Guard<GroupObject, InviteToGroup>,
    /// `None` for no limit.
    pub max_uses: Option<u32>,
    /// UTC.
    pub expires_at: PrimitiveDateTime,
}

/// A page of invitations, newest first.
#[derive(Debug)]
pub struct ListInvitations {
    pub guard: Guard<Organization, Allowed<ReadMembers, Organization>>,
    pub page: PageRequest,
}

/// Revoke an invitation. An individual one goes with its `invited` member;
/// one whose member is no longer invited is `InvalidInput`. A public one
/// stops working, and the members it created stay; revoking it again is
/// `InvalidInput`. `NotFound` for an unknown invitation.
#[derive(Debug)]
pub struct RevokeInvitation {
    pub guard: CreateGuard,
    pub invitation: InvitationId,
}

/// A page of the invitation tree, newest first: only the rows of `inviter`
/// and of `invitee` when set.
#[derive(Debug)]
pub struct ListInvitationTree {
    pub guard: Guard<Organization, Allowed<ReadMembers, Organization>>,
    pub inviter: Option<Subject>,
    pub invitee: Option<MemberId>,
    pub page: PageRequest,
}

/// What the page of the invitation with `token` shows. Takes an attempt
/// from the client address `ip`.
#[derive(Debug)]
pub struct InspectInvitation {
    pub token: String,
    pub ip: IpAddr,
}

/// Accept the invitation with `token`: an individual one hands over its
/// member, until it is active; a public one creates a member in its group.
/// Takes an attempt from the client address `ip`.
#[derive(Debug)]
pub struct RedeemInvitation {
    pub token: String,
    pub ip: IpAddr,
}

impl InvitationService {
    async fn site(&self) -> Result<SiteMetadataConfig, Error> {
        self.config
            .process(LoadConfig::<SiteMetadataConfig>::new())
            .await
    }

    /// The display name of `subject`; `None` for an unknown one, or an
    /// invited member without one.
    async fn display_name(&self, subject: Subject) -> Result<Option<String>, Error> {
        Ok(match subject {
            Subject::Member(id) => self
                .db
                .process(FindMember { id: MemberId(id) })
                .await?
                .and_then(|member| member.display_name),
            Subject::ServiceAccount(id) => self
                .db
                .process(FindServiceAccount {
                    id: ServiceAccountId(id),
                })
                .await?
                .map(|account| account.display_name),
        })
    }

    /// Take one attempt from the client address `ip`.
    async fn admit(&self, ip: IpAddr) -> Result<(), InvitationError> {
        let limits = self
            .config
            .process(LoadConfig::<InvitationConfig>::new())
            .await?;
        let bucket = attempt_bucket(limits.max_attempts, limits.find_time_secs);
        match self
            .redis
            .process(bucket.acquire(address_name(ip).as_str(), 1))
            .await?
        {
            Admission::Allowed { .. } => Ok(()),
            Admission::Denied { retry_after } => Err(InvitationError::RateLimited { retry_after }),
        }
    }

    /// The invitation `token` redeems now; [`InvitationError::Unavailable`]
    /// for every reason it doesn't.
    async fn redeemable(&self, token: &str) -> Result<RedeemableInvitation, InvitationError> {
        if token.len() > MAX_TOKEN_LEN {
            return Err(InvitationError::Unavailable);
        }
        let invitation = self
            .db
            .process(FindInvitationByToken {
                token_hash: token::hash(token),
            })
            .await?
            .ok_or(InvitationError::Unavailable)?;
        let site = self.site().await?;
        let pending =
            StatusFacts::from(&invitation).status(now_utc()?) == InvitationStatus::Pending;
        if pending && kind_allowed(site.site_register_mode, invitation.kind) {
            Ok(invitation)
        } else {
            Err(InvitationError::Unavailable)
        }
    }

    async fn inspect(
        &self,
        input: InspectInvitation,
    ) -> Result<InvitationPreview, InvitationError> {
        self.admit(input.ip).await?;
        let invitation = self.redeemable(&input.token).await?;
        Ok(InvitationPreview {
            kind: invitation.kind,
            inviter_name: invitation.inviter_name,
            group_name: invitation.group_name,
            username: invitation.member_username,
            display_name: invitation.member_display_name,
            expires_at: invitation.expires_at,
        })
    }

    async fn redeem(&self, input: RedeemInvitation) -> Result<Redeemed, InvitationError> {
        self.admit(input.ip).await?;
        let invitation = self.redeemable(&input.token).await?;
        match (invitation.kind, invitation.member_id) {
            (InvitationKind::Individual, Some(member)) => Ok(Redeemed {
                member,
                username: invitation.member_username,
                display_name: invitation.member_display_name,
            }),
            (InvitationKind::Individual, None) => Err(InvitationError::Unavailable),
            (InvitationKind::Public, _) => self.redeem_public(&invitation).await,
        }
    }

    /// Create a member in a public invitation's group, while its creator
    /// could still let one in.
    async fn redeem_public(
        &self,
        invitation: &RedeemableInvitation,
    ) -> Result<Redeemed, InvitationError> {
        let (Some(inviter), Some(kind), Some(group)) = (
            invitation.created_by,
            invitation.created_by_kind,
            invitation.group_id,
        ) else {
            return Err(InvitationError::Unavailable);
        };
        let creator = subject_of(inviter, kind);
        let authz = self.resolver.authz(creator, SystemTime::now()).await?;
        let ancestors = self.resolver.ancestors(group).await?;
        let held = match authority(&authz, creator, group, ancestors.as_deref()) {
            None => return Err(InvitationError::Unavailable),
            Some(Authority::Organization) => None,
            Some(Authority::Maintainer(held)) => Some(held),
        };
        let member = MemberId::generate();
        let redemption = PublicRedemption {
            invitation: invitation.id,
            member,
            inviter,
            group,
            held,
            now: now_utc()?,
        };
        match committed(
            self.db
                .process(Transaction(RedeemPublicFlow::Start(redemption)))
                .await,
        ) {
            Ok(()) => {}
            Err(Error::NotFound | Error::PermissionsDenied) => {
                return Err(InvitationError::Unavailable);
            }
            Err(error) => return Err(error.into()),
        }
        self.publisher
            .publish(MemberCreated {
                member_id: member.0,
                invited: true,
            })
            .await?;
        self.publisher
            .publish(GroupMemberAdded {
                group_id: group.0,
                subject: EventSubject::Member(member.0),
                valid_from_ms: None,
                valid_until_ms: None,
            })
            .await?;
        Ok(Redeemed {
            member,
            username: None,
            display_name: None,
        })
    }

    /// Apply an individual invitation's presets, in order, until one fails.
    async fn apply(&self, presets: Presets) -> Result<(), Error> {
        for PresetMembership { guard, window } in presets.memberships {
            self.groups
                .process(AddGroupMember { guard, window })
                .await?;
        }
        for PresetGroupGrant {
            guard,
            role,
            window,
        } in presets.group_grants
        {
            self.roles
                .process(GrantGroupRole {
                    guard,
                    role,
                    window,
                })
                .await?;
        }
        for PresetOrganizationGrant {
            guard,
            role,
            window,
        } in presets.organization_grants
        {
            self.roles
                .process(GrantOrganizationRole {
                    guard,
                    role,
                    window,
                })
                .await?;
        }
        Ok(())
    }

    /// Revoke the invitation `id`, as [`RevokeInvitation`] does.
    async fn revoke(&self, id: InvitationId) -> Result<(), InvitationError> {
        let revoke = Revocation {
            invitation: id,
            at: now_utc()?,
        };
        let revoked = committed(
            self.db
                .process(Transaction(RevokeFlow::Start(revoke)))
                .await,
        )?;
        if let Revoked::Member(member) = revoked {
            self.publisher
                .publish(MemberPurged {
                    member_id: member.0,
                })
                .await?;
        }
        Ok(())
    }
}

impl Processor<CreateIndividualInvitation> for InvitationService {
    type Output = CreatedInvitation;
    type Error = InvitationError;

    #[tracing::instrument(skip_all, err)]
    async fn process(
        &self,
        input: CreateIndividualInvitation,
    ) -> Result<CreatedInvitation, InvitationError> {
        let creator = input.guard.subject().caller.subject();
        input
            .presets
            .check(&input.guard.subject().caller, input.member)?;
        let now = now_utc()?;
        if input.expires_at <= now {
            return Err(Error::InvalidInput.into());
        }
        let site = self.site().await?;
        if !kind_allowed(site.site_register_mode, InvitationKind::Individual) {
            return Err(InvitationError::NotAllowed);
        }
        let token = token::generate();
        let member = input.member;
        let new = NewIndividual {
            invitation: InvitationId::generate(),
            member,
            token_hash: token::hash(&token),
            created_by: subject_id(creator),
            username: input.username.map(|name| name.subject().clone()),
            display_name: input.display_name.map(|name| name.subject().clone()),
            email: input.email.clone(),
            expires_at: input.expires_at,
        };
        let invitation = committed(
            self.db
                .process(Transaction(IssueIndividualFlow::Start(new)))
                .await,
        )?;
        self.publisher
            .publish(MemberCreated {
                member_id: member.0,
                invited: true,
            })
            .await?;
        if let Err(refusal) = self.apply(input.presets).await {
            // Its token was never handed out: nobody can have used it.
            if let Err(error) = self.revoke(invitation.id).await {
                tracing::error!(
                    %error,
                    invitation = %invitation.id.0,
                    "could not withdraw an invitation whose preset failed"
                );
            }
            return Err(refusal.into());
        }
        let link = invitation_link(&site.web_origin, &token);
        if let Some(address) = input.email {
            self.publisher
                .publish(InvitationIssued {
                    invitation_id: invitation.id.0,
                    member_id: member.0,
                    address: address.as_str().to_owned(),
                    link: link.clone(),
                    inviter_name: self.display_name(creator).await?,
                    expires_at_ms: unix_ms(invitation.expires_at),
                })
                .await?;
        }
        Ok(CreatedInvitation {
            invitation: InvitationView::created(invitation, creator, now),
            token,
            link,
        })
    }
}

impl Processor<CreatePublicInvitation> for InvitationService {
    type Output = CreatedInvitation;
    type Error = InvitationError;

    #[tracing::instrument(skip_all, err)]
    async fn process(
        &self,
        input: CreatePublicInvitation,
    ) -> Result<CreatedInvitation, InvitationError> {
        let caller = &input.guard.subject().caller;
        same_caller(caller, &input.group.subject().caller)?;
        let now = now_utc()?;
        if input.expires_at <= now {
            return Err(Error::InvalidInput.into());
        }
        let max_uses = input
            .max_uses
            .map(|max| {
                i32::try_from(max)
                    .ok()
                    .filter(|max| *max > 0)
                    .ok_or(Error::InvalidInput)
            })
            .transpose()?;
        let site = self.site().await?;
        if !kind_allowed(site.site_register_mode, InvitationKind::Public) {
            return Err(InvitationError::NotAllowed);
        }
        let creator = caller.subject();
        // A maintainer may only pass down organization permissions it holds.
        let held = if via_organization(&input.group) {
            None
        } else {
            Some(
                self.resolver
                    .authz(creator, SystemTime::now())
                    .await?
                    .organization,
            )
        };
        let token = token::generate();
        let new = NewPublic {
            invitation: InvitationId::generate(),
            token_hash: token::hash(&token),
            created_by: subject_id(creator),
            group: input.group.subject().object.0,
            max_uses,
            expires_at: input.expires_at,
            held,
            now,
        };
        let invitation = committed(
            self.db
                .process(Transaction(IssuePublicFlow::Start(new)))
                .await,
        )?;
        Ok(CreatedInvitation {
            invitation: InvitationView::created(invitation, creator, now),
            link: invitation_link(&site.web_origin, &token),
            token,
        })
    }
}

impl Processor<ListInvitations> for InvitationService {
    type Output = Page<InvitationView>;
    type Error = InvitationError;

    #[tracing::instrument(skip_all, err)]
    async fn process(
        &self,
        input: ListInvitations,
    ) -> Result<Page<InvitationView>, InvitationError> {
        let now = now_utc()?;
        let rows = self
            .db
            .process(ListInvitationsPage {
                before: input.page.after.map(InvitationId),
                limit: input.page.limit(),
            })
            .await?;
        Ok(Page::from_rows(&input.page, rows, |row| row.id.0)
            .map(|row| InvitationView::listed(row, now)))
    }
}

impl Processor<RevokeInvitation> for InvitationService {
    type Output = ();
    type Error = InvitationError;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RevokeInvitation) -> Result<(), InvitationError> {
        self.revoke(input.invitation).await
    }
}

impl Processor<ListInvitationTree> for InvitationService {
    type Output = Page<InvitationEdgeView>;
    type Error = InvitationError;

    #[tracing::instrument(skip_all, err)]
    async fn process(
        &self,
        input: ListInvitationTree,
    ) -> Result<Page<InvitationEdgeView>, InvitationError> {
        let rows = self
            .db
            .process(ListInvitationTreePage {
                inviter: input.inviter.map(subject_id),
                invitee: input.invitee,
                before: input.page.after,
                limit: input.page.limit(),
            })
            .await?;
        Ok(Page::from_rows(&input.page, rows, |row| row.id).map(InvitationEdgeView::from))
    }
}

impl Processor<InspectInvitation> for InvitationService {
    type Output = InvitationPreview;
    type Error = InvitationError;

    #[tracing::instrument(skip_all)]
    async fn process(
        &self,
        input: InspectInvitation,
    ) -> Result<InvitationPreview, InvitationError> {
        logged(self.inspect(input).await)
    }
}

impl Processor<RedeemInvitation> for InvitationService {
    type Output = Redeemed;
    type Error = InvitationError;

    #[tracing::instrument(skip_all)]
    async fn process(&self, input: RedeemInvitation) -> Result<Redeemed, InvitationError> {
        logged(self.redeem(input).await)
    }
}

/// An individual invitation to create.
struct NewIndividual {
    invitation: InvitationId,
    member: MemberId,
    token_hash: TokenHash,
    created_by: SubjectId,
    username: Option<String>,
    display_name: Option<String>,
    email: Option<EmailAddress>,
    expires_at: PrimitiveDateTime,
}

enum IssueIndividualFlow {
    Start(NewIndividual),
    End(TxEnd<IssueIndividualFlow>),
}

tx_effect! {
    enum IssueIndividualEffect {
        write SubjectEntity,
        write MemberEntity,
        write ContactAddressEntity,
        write InvitationEntity,
        write InvitationTreeEntity,
    }
}

impl From<TxEnd<IssueIndividualFlow>> for IssueIndividualFlow {
    fn from(end: TxEnd<IssueIndividualFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for IssueIndividualFlow {
    type Capability = IssueIndividualEffect;
    type Database = Postgres;
    type Commit = InvitationEntity;
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let new = match state {
            Self::Start(new) => new,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let subject = SubjectId(new.member.0);
        try_run!(
            tx,
            InsertSubject {
                id: subject,
                kind: SubjectKind::Member,
            }
        );
        try_run!(
            tx,
            InsertMember {
                id: new.member,
                state: MemberState::Invited,
                username: new.username,
                display_name: new.display_name,
                locale: None,
            },
            conflict_is_invalid
        );
        if let Some(address) = new.email {
            try_run!(
                tx,
                InsertContactAddress {
                    id: ContactAddressId::generate(),
                    member: new.member,
                    address,
                    verified: false,
                },
                conflict_is_invalid
            );
        }
        let invitation = try_run!(
            tx,
            InsertInvitation {
                id: new.invitation,
                kind: InvitationKind::Individual,
                token_hash: new.token_hash,
                created_by: new.created_by,
                member: Some(new.member),
                group: None,
                max_uses: None,
                expires_at: new.expires_at,
            }
        );
        try_run!(
            tx,
            InsertInvitationEdge {
                id: Uuid::now_v7(),
                inviter: new.created_by,
                invitee: new.member,
                invitation: new.invitation,
            }
        );
        tx.end(Self::End(TxEnd::Commit {
            output: invitation,
            report: AuthzReport::subject(subject),
        }))
        .await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

/// A public invitation to create.
struct NewPublic {
    invitation: InvitationId,
    token_hash: TokenHash,
    created_by: SubjectId,
    group: GroupId,
    max_uses: Option<i32>,
    expires_at: PrimitiveDateTime,
    /// The creator's organization permissions when it acts as a maintainer:
    /// those the group passes down must be among them.
    held: Option<Vec<String>>,
    now: PrimitiveDateTime,
}

enum IssuePublicFlow {
    Start(NewPublic),
    End(TxEnd<IssuePublicFlow>),
}

tx_effect! {
    enum IssuePublicEffect {
        write InvitationEntity,
        read GroupEntity,
        read OrganizationRoleGrantEntity,
        read RolePermissionEntity,
    }
}

impl From<TxEnd<IssuePublicFlow>> for IssuePublicFlow {
    fn from(end: TxEnd<IssuePublicFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for IssuePublicFlow {
    type Capability = IssuePublicEffect;
    type Database = Postgres;
    type Commit = InvitationEntity;
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let new = match state {
            Self::Start(new) => new,
            end @ Self::End(_) => return tx.end(end).await,
        };
        if let Some(held) = &new.held {
            let passed_down = try_run!(
                tx,
                OrganizationPermissionsAboveGroup {
                    group: new.group,
                    now: new.now,
                }
            );
            if passed_down
                .iter()
                .any(|permission| !held.contains(permission))
            {
                bail!(tx, Error::PermissionsDenied);
            }
        }
        let invitation = try_run!(
            tx,
            InsertInvitation {
                id: new.invitation,
                kind: InvitationKind::Public,
                token_hash: new.token_hash,
                created_by: new.created_by,
                member: None,
                group: Some(new.group),
                max_uses: new.max_uses,
                expires_at: new.expires_at,
            },
            missing_is_not_found
        );
        tx.end(Self::End(TxEnd::Commit {
            output: invitation,
            report: AuthzReport::default(),
        }))
        .await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

/// A revocation to run.
struct Revocation {
    invitation: InvitationId,
    /// UTC.
    at: PrimitiveDateTime,
}

/// What a revocation removed.
enum Revoked {
    /// An individual invitation's member, deleted with it.
    Member(MemberId),
    /// A public invitation, marked revoked.
    Public,
}

enum RevokeFlow {
    Start(Revocation),
    End(TxEnd<RevokeFlow>),
}

tx_effect! {
    enum RevokeEffect {
        write InvitationEntity,
        write InvitationTreeEntity,
        write SubjectEntity,
        write MemberEntity,
    }
}

impl From<TxEnd<RevokeFlow>> for RevokeFlow {
    fn from(end: TxEnd<RevokeFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for RevokeFlow {
    type Capability = RevokeEffect;
    type Database = Postgres;
    type Commit = Revoked;
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let revocation = match state {
            Self::Start(revocation) => revocation,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let id = revocation.invitation;
        let Some(invitation) = try_run!(tx, FindInvitation { id }) else {
            bail!(tx, Error::NotFound);
        };
        let end = match (invitation.kind, invitation.member_id) {
            (InvitationKind::Individual, Some(member)) => {
                // The member lock, not the invitation's, serializes this with
                // its activation and the purge job.
                let Some(row) = try_run!(tx, LockMember { id: member }) else {
                    bail!(tx, Error::NotFound);
                };
                if row.state != MemberState::Invited {
                    bail!(tx, Error::InvalidInput);
                }
                let subject = SubjectId(member.0);
                try_run!(tx, DeleteInvitationEdge { invitee: member });
                try_run!(tx, DeleteSubject { id: subject });
                TxEnd::Commit {
                    output: Revoked::Member(member),
                    report: AuthzReport::subject(subject),
                }
            }
            (InvitationKind::Individual, None) => bail!(tx, Error::NotFound),
            (InvitationKind::Public, _) => {
                if !try_run!(
                    tx,
                    RevokePublicInvitation {
                        id,
                        at: revocation.at,
                    }
                ) {
                    bail!(tx, Error::InvalidInput);
                }
                TxEnd::Commit {
                    output: Revoked::Public,
                    report: AuthzReport::default(),
                }
            }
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

/// A redemption of a public invitation to run.
struct PublicRedemption {
    invitation: InvitationId,
    /// The member to create.
    member: MemberId,
    /// The invitation's creator.
    inviter: SubjectId,
    group: GroupId,
    /// As in [`NewPublic::held`].
    held: Option<Vec<String>>,
    /// UTC.
    now: PrimitiveDateTime,
}

enum RedeemPublicFlow {
    Start(PublicRedemption),
    End(TxEnd<RedeemPublicFlow>),
}

tx_effect! {
    enum RedeemPublicEffect {
        write InvitationEntity,
        write SubjectEntity,
        write MemberEntity,
        write GroupMembershipEntity,
        write InvitationTreeEntity,
        read GroupEntity,
        read OrganizationRoleGrantEntity,
        read RolePermissionEntity,
    }
}

impl From<TxEnd<RedeemPublicFlow>> for RedeemPublicFlow {
    fn from(end: TxEnd<RedeemPublicFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for RedeemPublicFlow {
    type Capability = RedeemPublicEffect;
    type Database = Postgres;
    type Commit = ();
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let redemption = match state {
            Self::Start(redemption) => redemption,
            end @ Self::End(_) => return tx.end(end).await,
        };
        // Taken first: concurrent redemptions queue on the row, so the
        // last use goes to one of them.
        if !try_run!(
            tx,
            UsePublicInvitation {
                id: redemption.invitation,
                now: redemption.now,
            }
        ) {
            bail!(tx, Error::NotFound);
        }
        if let Some(held) = &redemption.held {
            let passed_down = try_run!(
                tx,
                OrganizationPermissionsAboveGroup {
                    group: redemption.group,
                    now: redemption.now,
                }
            );
            if passed_down
                .iter()
                .any(|permission| !held.contains(permission))
            {
                bail!(tx, Error::PermissionsDenied);
            }
        }
        let subject = SubjectId(redemption.member.0);
        try_run!(
            tx,
            InsertSubject {
                id: subject,
                kind: SubjectKind::Member,
            }
        );
        try_run!(
            tx,
            InsertMember {
                id: redemption.member,
                state: MemberState::Invited,
                username: None,
                display_name: None,
                locale: None,
            }
        );
        try_run!(
            tx,
            InsertGroupMembership {
                group: redemption.group,
                subject,
                valid_from: None,
                valid_until: None,
            },
            missing_is_not_found
        );
        try_run!(
            tx,
            InsertInvitationEdge {
                id: Uuid::now_v7(),
                inviter: redemption.inviter,
                invitee: redemption.member,
                invitation: redemption.invitation,
            },
            missing_is_not_found
        );
        tx.end(Self::End(TxEnd::Commit {
            output: (),
            report: AuthzReport::subject(subject),
        }))
        .await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::redis::authz::GroupPermissions;
    use time::{Date, Month, Time};

    fn day(day: u8) -> PrimitiveDateTime {
        PrimitiveDateTime::new(
            Date::from_calendar_date(2026, Month::December, day).unwrap(),
            Time::MIDNIGHT,
        )
    }

    #[test]
    fn the_register_mode_decides_which_kinds_exist() {
        use InvitationKind::{Individual, Public};
        use RegisterMode::{Close, OnlyInvited, PublicAvailable};
        let allowed = |mode| {
            [Individual, Public]
                .into_iter()
                .filter(|kind| kind_allowed(mode, *kind))
                .collect::<Vec<_>>()
        };
        assert_eq!(allowed(PublicAvailable), [Individual, Public]);
        assert_eq!(allowed(OnlyInvited), [Individual]);
        assert_eq!(allowed(Close), []);
    }

    #[test]
    fn a_link_is_a_page_of_the_web_origin() {
        let origin = WebOrigin::try_from("https://id.example.com".to_owned()).unwrap();
        assert_eq!(
            invitation_link(&origin, "inv_abc"),
            "https://id.example.com/invitations/inv_abc"
        );
    }

    fn individual(member_state: MemberState) -> StatusFacts {
        StatusFacts {
            kind: InvitationKind::Individual,
            member_state: Some(member_state),
            max_uses: None,
            use_count: 0,
            expires_at: day(10),
            revoked_at: None,
        }
    }

    fn public(max_uses: Option<i32>, use_count: i32) -> StatusFacts {
        StatusFacts {
            kind: InvitationKind::Public,
            member_state: None,
            max_uses,
            use_count,
            expires_at: day(10),
            revoked_at: None,
        }
    }

    #[test]
    fn an_individual_invitation_is_pending_until_its_member_is_active_or_it_expires() {
        use InvitationStatus::{Accepted, Expired, Pending};
        assert_eq!(individual(MemberState::Invited).status(day(9)), Pending);
        assert_eq!(individual(MemberState::Invited).status(day(10)), Expired);
        for state in [
            MemberState::Active,
            MemberState::Suspended,
            MemberState::Deleted,
        ] {
            // Accepted is the more telling answer once both hold.
            assert_eq!(individual(state).status(day(9)), Accepted);
            assert_eq!(individual(state).status(day(11)), Accepted);
        }
    }

    #[test]
    fn a_public_invitation_ends_when_revoked_expired_or_used_up() {
        use InvitationStatus::{Expired, Pending, Revoked, UsedUp};
        assert_eq!(public(None, 1_000).status(day(9)), Pending);
        assert_eq!(public(Some(2), 1).status(day(9)), Pending);
        assert_eq!(public(Some(2), 2).status(day(9)), UsedUp);
        assert_eq!(public(Some(2), 1).status(day(10)), Expired);
        let revoked = StatusFacts {
            revoked_at: Some(day(1)),
            ..public(Some(2), 1)
        };
        assert_eq!(revoked.status(day(9)), Revoked);
    }

    fn name<P: rebac::Permission>() -> String {
        PermissionSpec::of::<P>().name.to_owned()
    }

    fn authz(organization: Vec<String>, group: Vec<GroupPermissions>) -> SubjectAuthz {
        SubjectAuthz {
            active: true,
            organization,
            group,
            ..SubjectAuthz::default()
        }
    }

    #[test]
    fn a_creator_keeps_its_authority_only_while_its_guards_would_still_hold() {
        let creator = Subject::Member(Uuid::from_u128(1));
        let parent = Uuid::from_u128(10);
        let group = GroupId(Uuid::from_u128(11));
        let ancestors = [group.0, parent];
        let maintainer_of = |anchor| GroupPermissions {
            anchor,
            permissions: vec![name::<WriteGroupMembers>()],
        };
        let check = |authz: &SubjectAuthz, ancestors: Option<&[Uuid]>| {
            authority(authz, creator, group, ancestors)
        };

        let admin = authz(vec![name::<WriteGroups>(), name::<WriteMembers>()], vec![]);
        assert_eq!(
            check(&admin, Some(&ancestors)),
            Some(Authority::Organization)
        );

        let root = SubjectAuthz {
            root: true,
            ..authz(vec![], vec![])
        };
        assert_eq!(
            check(&root, Some(&ancestors)),
            Some(Authority::Organization)
        );

        // A maintainer of a group above counts; it keeps its own
        // organization permissions to compare with what the group passes
        // down.
        let maintainer = authz(vec![name::<WriteMembers>()], vec![maintainer_of(parent)]);
        assert_eq!(
            check(&maintainer, Some(&ancestors)),
            Some(Authority::Maintainer(vec![name::<WriteMembers>()]))
        );
        // ...but not once the group is gone, nor for another group.
        assert_eq!(check(&maintainer, None), None);
        let elsewhere = authz(
            vec![name::<WriteMembers>()],
            vec![maintainer_of(Uuid::from_u128(99))],
        );
        assert_eq!(check(&elsewhere, Some(&ancestors)), None);

        // Adding to the group without creating members is not enough.
        let no_members = authz(vec![name::<WriteGroups>()], vec![]);
        assert_eq!(check(&no_members, Some(&ancestors)), None);

        // An inactive creator holds nothing.
        let inactive = SubjectAuthz {
            active: false,
            ..admin
        };
        assert_eq!(check(&inactive, Some(&ancestors)), None);
    }
}
