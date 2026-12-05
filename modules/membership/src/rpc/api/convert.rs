//! Conversions between the wire types of `app.membership.api` and the domain
//! types of the services. Every malformed value is [`Error::InvalidInput`].

use crate::entities::db::access_rule::ResourceKey;
use crate::entities::db::group::GroupId;
use crate::entities::db::member::ActiveMemberNames;
use crate::entities::db::role::{RoleId, RoleKind};
use crate::services::access::HolderObject;
use crate::services::access_rule::AccessRuleView;
use crate::services::group::{GroupMembershipView, GroupView};
use crate::services::invitation::{
    InvitationEdgeView, InvitationKind, InvitationStatus, InvitationView,
};
use crate::services::join_request::{JoinRequestState, JoinRequestView};
use crate::services::member::{ContactAddressView, MemberId, MemberState, MemberView};
use crate::services::page::{Page, PageRequest};
use crate::services::role::{
    EffectivePermissionsView, GroupGrantView, OrganizationGrantView, PermissionView, RoleView,
};
use crate::services::service_account::{ServiceAccountState, ServiceAccountView};
use crate::services::window::Window;
use app_protobuf::membership::api as pb;
use base::Error;
use base::config::{RegisterMode, SiteMetadataConfig};
use base::rpc::convert::{primitive, timestamp, uuid};
use rebac::{Access, Scope, Subject};
use type_safe_data::mail::EmailAddress;
use uuid::Uuid;
use wakuwaku::proof::{Proven, PureVerifier, ValidateError};

/// An email address.
pub(crate) fn email(text: String) -> Result<EmailAddress, Error> {
    EmailAddress::new(text).ok_or(Error::InvalidInput)
}

/// An optional UUID string; `None` and `""` both mean unset.
pub(crate) fn optional_uuid(text: Option<&str>) -> Result<Option<Uuid>, Error> {
    match text {
        None | Some("") => Ok(None),
        Some(text) => uuid(text).map(Some),
    }
}

/// `value` proven by `verifier`; a denial is `InvalidInput`.
pub(crate) fn verified<P>(
    verifier: &PureVerifier<String, P, str>,
    value: String,
) -> Result<Proven<String, P>, Error> {
    verifier.prove(value).map_err(|error| match error {
        ValidateError::Deny(_) => Error::InvalidInput,
        ValidateError::IoError(never) => match never {},
    })
}

/// A subject the request must name.
pub(crate) fn subject(subject: Option<&pb::Subject>) -> Result<Subject, Error> {
    match subject.and_then(|subject| subject.kind.as_ref()) {
        Some(pb::subject::Kind::MemberId(id)) => Ok(Subject::Member(uuid(id)?)),
        Some(pb::subject::Kind::ServiceAccountId(id)) => Ok(Subject::ServiceAccount(uuid(id)?)),
        None => Err(Error::InvalidInput),
    }
}

/// A subject the request may name; an unset message is `None`.
pub(crate) fn optional_subject(subject: Option<&pb::Subject>) -> Result<Option<Subject>, Error> {
    subject
        .map(|subject| self::subject(Some(subject)))
        .transpose()
}

/// The wire form of a subject.
pub(crate) fn subject_proto(subject: Subject) -> pb::Subject {
    let kind = match subject {
        Subject::Member(id) => pb::subject::Kind::MemberId(id.to_string()),
        Subject::ServiceAccount(id) => pb::subject::Kind::ServiceAccountId(id.to_string()),
    };
    pb::Subject { kind: Some(kind) }
}

/// The page a request asks for; an unset page is the first page of the
/// default size.
pub(crate) fn page(page: Option<&pb::PageRequest>) -> Result<PageRequest, Error> {
    let Some(page) = page else {
        return Ok(PageRequest::default());
    };
    Ok(PageRequest {
        size: page.page_size,
        after: optional_uuid(Some(&page.page_token))?,
    })
}

/// The `next_page_token` of a page: the next `after`, or `""` on the last
/// page.
pub(crate) fn next_page_token<T>(page: &Page<T>) -> String {
    page.next.map(|id| id.to_string()).unwrap_or_default()
}

/// A validity window; an unset message or side is open.
pub(crate) fn window(window: Option<&pb::Window>) -> Result<Window, Error> {
    let Some(window) = window else {
        return Ok(Window::default());
    };
    Ok(Window {
        from: window.valid_from.as_ref().map(primitive).transpose()?,
        until: window.valid_until.as_ref().map(primitive).transpose()?,
    })
}

/// The wire form of a validity window.
pub(crate) fn window_proto(window: Window) -> pb::Window {
    pb::Window {
        valid_from: window.from.map(timestamp),
        valid_until: window.until.map(timestamp),
    }
}

/// A member state filter; `UNSPECIFIED` or an unknown value is invalid.
pub(crate) fn member_state(state: i32) -> Result<MemberState, Error> {
    match pb::MemberState::try_from(state).map_err(|_| Error::InvalidInput)? {
        pb::MemberState::Unspecified => Err(Error::InvalidInput),
        pb::MemberState::Invited => Ok(MemberState::Invited),
        pb::MemberState::Active => Ok(MemberState::Active),
        pb::MemberState::Suspended => Ok(MemberState::Suspended),
        pb::MemberState::Deleted => Ok(MemberState::Deleted),
    }
}

fn member_state_proto(state: MemberState) -> pb::MemberState {
    match state {
        MemberState::Invited => pb::MemberState::Invited,
        MemberState::Active => pb::MemberState::Active,
        MemberState::Suspended => pb::MemberState::Suspended,
        MemberState::Deleted => pb::MemberState::Deleted,
    }
}

/// A service-account state filter; `UNSPECIFIED` or an unknown value is
/// invalid.
pub(crate) fn service_account_state(state: i32) -> Result<ServiceAccountState, Error> {
    match pb::ServiceAccountState::try_from(state).map_err(|_| Error::InvalidInput)? {
        pb::ServiceAccountState::Unspecified => Err(Error::InvalidInput),
        pb::ServiceAccountState::Active => Ok(ServiceAccountState::Active),
        pb::ServiceAccountState::Suspended => Ok(ServiceAccountState::Suspended),
        pb::ServiceAccountState::Deleted => Ok(ServiceAccountState::Deleted),
    }
}

fn service_account_state_proto(state: ServiceAccountState) -> pb::ServiceAccountState {
    match state {
        ServiceAccountState::Active => pb::ServiceAccountState::Active,
        ServiceAccountState::Suspended => pb::ServiceAccountState::Suspended,
        ServiceAccountState::Deleted => pb::ServiceAccountState::Deleted,
    }
}

/// A role scope; `UNSPECIFIED` or an unknown value is invalid.
pub(crate) fn scope(scope: i32) -> Result<Scope, Error> {
    match pb::Scope::try_from(scope).map_err(|_| Error::InvalidInput)? {
        pb::Scope::Unspecified => Err(Error::InvalidInput),
        pb::Scope::Organization => Ok(Scope::Organization),
        pb::Scope::Group => Ok(Scope::Group),
    }
}

fn scope_proto(scope: Scope) -> pb::Scope {
    match scope {
        Scope::Organization => pb::Scope::Organization,
        Scope::Group => pb::Scope::Group,
    }
}

/// A registration mode; `UNSPECIFIED` or an unknown value is invalid.
pub(crate) fn register_mode(mode: i32) -> Result<RegisterMode, Error> {
    match pb::RegisterMode::try_from(mode).map_err(|_| Error::InvalidInput)? {
        pb::RegisterMode::Unspecified => Err(Error::InvalidInput),
        pb::RegisterMode::PublicAvailable => Ok(RegisterMode::PublicAvailable),
        pb::RegisterMode::OnlyInvited => Ok(RegisterMode::OnlyInvited),
        pb::RegisterMode::Close => Ok(RegisterMode::Close),
    }
}

/// The wire form of a registration mode.
pub(crate) fn register_mode_proto(mode: RegisterMode) -> pb::RegisterMode {
    match mode {
        RegisterMode::PublicAvailable => pb::RegisterMode::PublicAvailable,
        RegisterMode::OnlyInvited => pb::RegisterMode::OnlyInvited,
        RegisterMode::Close => pb::RegisterMode::Close,
    }
}

/// The wire form of the site's settings.
pub(crate) fn site_settings(site: SiteMetadataConfig) -> pb::SiteSettings {
    pb::SiteSettings {
        site_name: site.site_name,
        site_description: site.site_description,
        register_mode: register_mode_proto(site.site_register_mode).into(),
        default_locale: site.default_locale,
        web_origin: site.web_origin.into(),
    }
}

fn access_proto(access: Access) -> pb::Access {
    match access {
        Access::Read => pb::Access::Read,
        Access::Write => pb::Access::Write,
    }
}

fn role_kind_proto(kind: RoleKind) -> pb::RoleKind {
    match kind {
        RoleKind::Root => pb::RoleKind::Root,
        RoleKind::Secret => pb::RoleKind::Secret,
        RoleKind::IdentityAdmin => pb::RoleKind::IdentityAdmin,
        RoleKind::GroupMaintainer => pb::RoleKind::GroupMaintainer,
        RoleKind::Custom => pb::RoleKind::Custom,
    }
}

fn contact_address(address: ContactAddressView) -> pb::ContactAddress {
    pb::ContactAddress {
        id: address.id.0.to_string(),
        address: address.address.as_str().to_owned(),
        verified: address.verified,
        is_primary: address.is_primary,
        created_at: Some(timestamp(address.created_at)),
        is_notification: address.is_notification,
    }
}

/// The wire form of a member.
pub(crate) fn member(member: MemberView) -> pb::Member {
    pb::Member {
        id: member.id.0.to_string(),
        state: member_state_proto(member.state).into(),
        username: member.username,
        display_name: member.display_name,
        locale: member.locale,
        created_at: Some(timestamp(member.created_at)),
        updated_at: Some(timestamp(member.updated_at)),
        deleted_at: member.deleted_at.map(timestamp),
        contact_addresses: member
            .contact_addresses
            .into_iter()
            .map(contact_address)
            .collect(),
    }
}

/// The wire form of a service account.
pub(crate) fn service_account(account: ServiceAccountView) -> pb::ServiceAccount {
    pb::ServiceAccount {
        id: account.id.0.to_string(),
        state: service_account_state_proto(account.state).into(),
        username: account.username,
        display_name: account.display_name,
        created_at: Some(timestamp(account.created_at)),
        updated_at: Some(timestamp(account.updated_at)),
        deleted_at: account.deleted_at.map(timestamp),
    }
}

/// The wire form of a group.
pub(crate) fn group(group: GroupView) -> pb::Group {
    pb::Group {
        id: group.id.0.to_string(),
        slug: group.slug,
        name: group.name,
        description: group.description,
        parent_id: group.parent_id.map(|parent| parent.0.to_string()),
        created_at: Some(timestamp(group.created_at)),
        updated_at: Some(timestamp(group.updated_at)),
        accepts_join_requests: group.accepts_join_requests,
    }
}

/// The wire form of a direct group membership.
pub(crate) fn membership(membership: GroupMembershipView) -> pb::GroupMembership {
    let (group_slug, group_name, username, display_name) = match membership.names {
        Some(names) => (
            Some(names.group_slug),
            Some(names.group_name),
            names.username,
            names.display_name,
        ),
        None => (None, None, None, None),
    };
    pb::GroupMembership {
        group_id: membership.group_id.0.to_string(),
        subject: Some(subject_proto(membership.subject)),
        window: Some(window_proto(membership.window)),
        created_at: Some(timestamp(membership.created_at)),
        group_slug,
        group_name,
        username,
        display_name,
    }
}

/// The wire form of a member found for a group.
pub(crate) fn group_candidate(member: ActiveMemberNames) -> pb::GroupCandidate {
    pb::GroupCandidate {
        member_id: member.id.0.to_string(),
        username: member.username,
        display_name: member.display_name,
    }
}

/// The wire form of a permission.
pub(crate) fn permission(permission: PermissionView) -> pb::Permission {
    pb::Permission {
        name: permission.name,
        scope: scope_proto(permission.scope).into(),
        access: access_proto(permission.access).into(),
        description: permission.description,
    }
}

/// The wire form of a role.
pub(crate) fn role(role: RoleView) -> pb::Role {
    pb::Role {
        id: role.id.0.to_string(),
        kind: role_kind_proto(role.kind).into(),
        scope: scope_proto(role.scope).into(),
        name: role.name,
        description: role.description,
        permissions: role.permissions,
        created_at: Some(timestamp(role.created_at)),
        updated_at: Some(timestamp(role.updated_at)),
    }
}

/// The wire form of an organization grant.
pub(crate) fn organization_grant(grant: OrganizationGrantView) -> pb::OrganizationGrant {
    let holder = match grant.holder {
        HolderObject::Subject(subject) => {
            pb::organization_grant::Holder::Subject(subject_proto(subject))
        }
        HolderObject::Group(group) => pb::organization_grant::Holder::GroupId(group.0.to_string()),
    };
    let (role_name, group_name) = match grant.names {
        Some(names) => (Some(names.role_name), names.group_name),
        None => (None, None),
    };
    pb::OrganizationGrant {
        id: grant.id.to_string(),
        role_id: grant.role_id.0.to_string(),
        holder: Some(holder),
        window: Some(window_proto(grant.window)),
        created_at: Some(timestamp(grant.created_at)),
        role_name,
        group_name,
    }
}

/// The wire form of a group grant.
pub(crate) fn group_grant(grant: GroupGrantView) -> pb::GroupGrant {
    let (role_name, group_name, username, display_name) = match grant.names {
        Some(names) => (
            Some(names.role_name),
            Some(names.group_name),
            names.username,
            names.display_name,
        ),
        None => (None, None, None, None),
    };
    pb::GroupGrant {
        id: grant.id.to_string(),
        role_id: grant.role_id.0.to_string(),
        group_id: grant.group_id.0.to_string(),
        subject: Some(subject_proto(grant.subject)),
        window: Some(window_proto(grant.window)),
        created_at: Some(timestamp(grant.created_at)),
        role_name,
        group_name,
        username,
        display_name,
    }
}

/// The wire form of a subject's effective permissions.
pub(crate) fn effective_permissions(view: EffectivePermissionsView) -> pb::EffectivePermissions {
    pb::EffectivePermissions {
        active: view.active,
        root: view.root,
        secret: view.secret,
        organization_permissions: view.organization,
        group_permissions: view
            .group
            .into_iter()
            .map(|entry| pb::GroupPermissions {
                group_id: entry.anchor.0.to_string(),
                permissions: entry.permissions,
            })
            .collect(),
    }
}

/// A group ID string.
pub(crate) fn group_id(text: &str) -> Result<GroupId, Error> {
    uuid(text).map(GroupId)
}

/// A role ID string.
pub(crate) fn role_id(text: &str) -> Result<RoleId, Error> {
    uuid(text).map(RoleId)
}

/// A resource the request must name.
pub(crate) fn resource(resource: Option<&pb::Resource>) -> Result<ResourceKey, Error> {
    let resource = resource.ok_or(Error::InvalidInput)?;
    Ok(ResourceKey {
        kind: resource.kind.clone(),
        id: uuid(&resource.id)?,
    })
}

/// The wire form of an access rule.
pub(crate) fn access_rule(rule: AccessRuleView) -> pb::AccessRule {
    pb::AccessRule {
        resource: Some(pb::Resource {
            kind: rule.resource.kind,
            id: rule.resource.id.to_string(),
        }),
        owner: rule.owner.map(subject_proto),
        everyone: rule.everyone,
        group_ids: rule
            .groups
            .iter()
            .map(|group| group.0.to_string())
            .collect(),
        role_ids: rule.roles.iter().map(|role| role.0.to_string()).collect(),
        created_at: Some(timestamp(rule.created_at)),
        updated_at: Some(timestamp(rule.updated_at)),
    }
}

/// The wire form of an invitation kind.
pub(crate) fn invitation_kind_proto(kind: InvitationKind) -> pb::InvitationKind {
    match kind {
        InvitationKind::Individual => pb::InvitationKind::Individual,
        InvitationKind::Public => pb::InvitationKind::Public,
    }
}

fn invitation_status_proto(status: InvitationStatus) -> pb::InvitationStatus {
    match status {
        InvitationStatus::Pending => pb::InvitationStatus::Pending,
        InvitationStatus::Accepted => pb::InvitationStatus::Accepted,
        InvitationStatus::Expired => pb::InvitationStatus::Expired,
        InvitationStatus::Revoked => pb::InvitationStatus::Revoked,
        InvitationStatus::UsedUp => pb::InvitationStatus::UsedUp,
    }
}

/// The wire form of an invitation.
pub(crate) fn invitation(invitation: InvitationView) -> pb::Invitation {
    pb::Invitation {
        id: invitation.id.0.to_string(),
        kind: invitation_kind_proto(invitation.kind).into(),
        status: invitation_status_proto(invitation.status).into(),
        created_by: invitation.created_by.map(subject_proto),
        member_id: invitation.member_id.map(|id| id.0.to_string()),
        group_id: invitation.group_id.map(|id| id.0.to_string()),
        max_uses: invitation.max_uses,
        use_count: invitation.use_count,
        expires_at: Some(timestamp(invitation.expires_at)),
        revoked_at: invitation.revoked_at.map(timestamp),
        created_at: Some(timestamp(invitation.created_at)),
    }
}

/// The wire form of a row of the invitation tree.
pub(crate) fn invitation_edge(edge: InvitationEdgeView) -> pb::InvitationTreeEdge {
    pb::InvitationTreeEdge {
        id: edge.id.to_string(),
        inviter: edge.inviter.map(subject_proto),
        invitee_member_id: edge.invitee.map(|id| id.0.to_string()),
        invitation_id: edge.invitation_id.map(|id| id.0.to_string()),
        created_at: Some(timestamp(edge.created_at)),
    }
}

fn join_request_state_proto(state: JoinRequestState) -> pb::JoinRequestState {
    match state {
        JoinRequestState::Pending => pb::JoinRequestState::Pending,
        JoinRequestState::Approved => pb::JoinRequestState::Approved,
        JoinRequestState::Rejected => pb::JoinRequestState::Rejected,
        JoinRequestState::Expired => pb::JoinRequestState::Expired,
    }
}

/// The wire form of a join request.
pub(crate) fn join_request(request: JoinRequestView) -> pb::JoinRequest {
    pb::JoinRequest {
        id: request.id.to_string(),
        group_id: request.group_id.0.to_string(),
        group_name: request.group_name,
        member_id: request.member_id.0.to_string(),
        username: request.username,
        display_name: request.display_name,
        state: join_request_state_proto(request.state).into(),
        expires_at: Some(timestamp(request.expires_at)),
        decided_by: request.decided_by.map(subject_proto),
        closed_at: request.closed_at.map(timestamp),
        created_at: Some(timestamp(request.created_at)),
    }
}

/// A member ID string.
pub(crate) fn member_id(text: &str) -> Result<MemberId, Error> {
    uuid(text).map(MemberId)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subject_needs_a_valid_kind() {
        assert!(subject(None).is_err());
        assert!(subject(Some(&pb::Subject { kind: None })).is_err());
        let bad = pb::Subject {
            kind: Some(pb::subject::Kind::MemberId("nope".into())),
        };
        assert!(subject(Some(&bad)).is_err());
        let id = Uuid::now_v7();
        assert_eq!(
            subject(Some(&subject_proto(Subject::ServiceAccount(id)))).unwrap(),
            Subject::ServiceAccount(id)
        );
    }

    #[test]
    fn page_tokens_are_ids() {
        assert_eq!(page(None).unwrap(), PageRequest::default());
        let id = Uuid::now_v7();
        let request = pb::PageRequest {
            page_size: 10,
            page_token: id.to_string(),
        };
        assert_eq!(
            page(Some(&request)).unwrap(),
            PageRequest {
                size: 10,
                after: Some(id)
            }
        );
        let bad = pb::PageRequest {
            page_size: 0,
            page_token: "nope".into(),
        };
        assert!(matches!(page(Some(&bad)), Err(Error::InvalidInput)));
        let last: Page<()> = Page {
            items: vec![],
            next: None,
        };
        assert_eq!(next_page_token(&last), "");
    }

    #[test]
    fn unspecified_enums_are_invalid() {
        assert!(matches!(member_state(0), Err(Error::InvalidInput)));
        assert!(matches!(member_state(99), Err(Error::InvalidInput)));
        assert_eq!(member_state(2).unwrap(), MemberState::Active);
        assert!(matches!(scope(0), Err(Error::InvalidInput)));
        assert_eq!(scope(2).unwrap(), Scope::Group);
        assert!(matches!(register_mode(0), Err(Error::InvalidInput)));
        assert!(matches!(register_mode(99), Err(Error::InvalidInput)));
        assert!(matches!(register_mode(2), Ok(RegisterMode::OnlyInvited)));
    }
}
