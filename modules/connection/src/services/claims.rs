//! `ClaimsService`: the claims about a member an application receives, in
//! its ID tokens and from the userinfo endpoint.
//!
//! The scopes a token carries decide what is released:
//!
//! - `profile`: `name`, `preferred_username`, `locale`, `updated_at`. In
//!   ID tokens only when the client's `profile_in_id_token` is set.
//! - `email` (userinfo only): `email`, `email_verified` of the primary
//!   contact address.
//! - `groups` (userinfo only): the slugs of the member's effective groups
//!   under the client's groups claim, narrowed by its group filter.
//! - `roles` (userinfo only): the names of every role the member holds
//!   under the client's roles claim.
//!
//! A deployment adds claims in code with an [`ExtraClaims`] implementation.

use crate::entities::db::application::ApplicationId;
use crate::entities::db::oidc_client::OidcClientEntity;
use crate::services::spec::RESERVED_CLAIM_NAMES;
use crate::services::token::claims::unix_secs;
use base::Error;
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::query::{ClaimSubject, FindClaimSubject, MembershipQueryService};
use serde_json::{Map, Value};
use std::pin::Pin;
use std::sync::Arc;
use std::time::SystemTime;
use uuid::Uuid;

/// The scope that releases the profile claims.
pub const PROFILE: &str = "profile";
/// The scope that releases the email claims.
pub const EMAIL: &str = "email";
/// The scope that releases the groups claim.
pub const GROUPS: &str = "groups";
/// The scope that releases the roles claim.
pub const ROLES: &str = "roles";

/// Where claims go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimsTarget {
    IdToken,
    UserInfo,
}

/// An OIDC client's claim settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimSettings {
    pub groups_claim: String,
    pub roles_claim: String,
    /// Group IDs; only these groups are released. Empty: every group.
    pub group_filter: Vec<Uuid>,
    /// Whether the `profile` claims also go in the ID token.
    pub profile_in_id_token: bool,
}

impl ClaimSettings {
    /// The claim settings of `client`.
    pub fn of(client: &OidcClientEntity) -> Self {
        Self {
            groups_claim: client.groups_claim.clone(),
            roles_claim: client.roles_claim.clone(),
            group_filter: client.group_filter.clone(),
            profile_in_id_token: client.profile_in_id_token,
        }
    }
}

/// Whether `scopes` include `scope`.
fn granted(scopes: &[String], scope: &str) -> bool {
    scopes.iter().any(|granted| granted == scope)
}

/// Whether claims for `target` need the directory: the userinfo endpoint
/// always does, an ID token only for the profile claims.
fn needs_directory(scopes: &[String], settings: &ClaimSettings, target: ClaimsTarget) -> bool {
    target == ClaimsTarget::UserInfo || (settings.profile_in_id_token && granted(scopes, PROFILE))
}

/// The directory's claims about `subject` that `scopes` release to
/// `target`, under `settings`. Never `sub`: callers add it.
pub fn directory_claims(
    subject: &ClaimSubject,
    scopes: &[String],
    settings: &ClaimSettings,
    target: ClaimsTarget,
) -> Map<String, Value> {
    let mut claims = Map::new();
    let user_info = target == ClaimsTarget::UserInfo;
    if granted(scopes, PROFILE) && (user_info || settings.profile_in_id_token) {
        let names = [
            ("name", &subject.display_name),
            ("preferred_username", &subject.username),
            ("locale", &subject.locale),
        ];
        for (claim, value) in names {
            if let Some(value) = value {
                claims.insert(claim.to_owned(), Value::from(value.as_str()));
            }
        }
        claims.insert(
            "updated_at".to_owned(),
            Value::from(unix_secs(subject.updated_at)),
        );
    }
    if !user_info {
        return claims;
    }
    if granted(scopes, EMAIL)
        && let Some(primary) = &subject.primary_address
    {
        claims.insert("email".to_owned(), Value::from(primary.address.as_str()));
        claims.insert("email_verified".to_owned(), Value::from(primary.verified));
    }
    if granted(scopes, GROUPS) {
        let slugs = subject
            .groups
            .iter()
            .filter(|group| {
                settings.group_filter.is_empty() || settings.group_filter.contains(&group.id.0)
            })
            .map(|group| Value::from(group.slug.as_str()))
            .collect();
        claims.insert(settings.groups_claim.clone(), Value::Array(slugs));
    }
    if granted(scopes, ROLES) {
        let names = subject
            .roles
            .iter()
            .map(|role| Value::from(role.as_str()))
            .collect();
        claims.insert(settings.roles_claim.clone(), Value::Array(names));
    }
    claims
}

/// Add `extra` to `claims`, dropping (with a warning) each claim whose
/// name is reserved or already taken.
pub fn merge_extra(claims: &mut Map<String, Value>, extra: Map<String, Value>) {
    for (key, value) in extra {
        if RESERVED_CLAIM_NAMES.contains(&key.as_str()) || claims.contains_key(&key) {
            tracing::warn!(claim = %key, "an extra claim was dropped: the name is taken");
            continue;
        }
        claims.insert(key, value);
    }
}

/// What [`ExtraClaims::claims`] returns.
pub type ClaimsFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Map<String, Value>, Error>> + Send + 'a>>;

/// Who the extra claims are for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraClaimsRequest {
    pub member: MemberId,
    pub application: ApplicationId,
    /// The scopes the token carries, sorted.
    pub scopes: Vec<String>,
    pub target: ClaimsTarget,
}

/// Claims a deployment adds in code. Replace [`NoExtraClaims`] in
/// `app-server`'s `services()` with your own.
///
/// A returned claim already present, or named in [`RESERVED_CLAIM_NAMES`],
/// is dropped with a warning. An error fails the request it is for.
pub trait ExtraClaims: Send + Sync + 'static {
    fn claims<'a>(&'a self, request: &'a ExtraClaimsRequest) -> ClaimsFuture<'a>;
}

/// Adds no claims.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoExtraClaims;

impl ExtraClaims for NoExtraClaims {
    fn claims<'a>(&'a self, _: &'a ExtraClaimsRequest) -> ClaimsFuture<'a> {
        Box::pin(async { Ok(Map::new()) })
    }
}

/// Builds the claims about members.
#[derive(Clone)]
pub struct ClaimsService {
    directory: MembershipQueryService,
    extra: Arc<dyn ExtraClaims>,
}

impl ClaimsService {
    pub fn new(directory: MembershipQueryService, extra: Arc<dyn ExtraClaims>) -> Self {
        Self { directory, extra }
    }
}

/// The claims about `member` that `scopes` release to `target` of
/// `application`, without `sub`; `None` when the member is not active.
#[derive(Debug, Clone)]
pub struct MemberClaims {
    pub member: MemberId,
    pub application: ApplicationId,
    pub scopes: Vec<String>,
    pub settings: ClaimSettings,
    pub target: ClaimsTarget,
}

impl Processor<MemberClaims> for ClaimsService {
    type Output = Option<Map<String, Value>>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: MemberClaims) -> Result<Option<Map<String, Value>>, Error> {
        // An ID token without profile claims skips the directory: the token
        // endpoint has already checked that the member may use the
        // application, so is active.
        let mut claims = if needs_directory(&input.scopes, &input.settings, input.target) {
            let subject = self
                .directory
                .process(FindClaimSubject {
                    member: input.member,
                    now: SystemTime::now(),
                })
                .await?;
            let Some(subject) = subject else {
                return Ok(None);
            };
            directory_claims(&subject, &input.scopes, &input.settings, input.target)
        } else {
            Map::new()
        };
        let request = ExtraClaimsRequest {
            member: input.member,
            application: input.application,
            scopes: input.scopes,
            target: input.target,
        };
        let extra = self.extra.claims(&request).await?;
        merge_extra(&mut claims, extra);
        Ok(Some(claims))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use membership::entities::db::group::{GroupId, GroupSlug};
    use membership::services::query::ClaimAddress;
    use serde_json::json;
    use time::macros::datetime;
    use type_safe_data::mail::EmailAddress;

    fn subject() -> ClaimSubject {
        ClaimSubject {
            username: Some("alice".to_owned()),
            display_name: Some("Alice".to_owned()),
            locale: Some("ja".to_owned()),
            updated_at: datetime!(2026-01-01 00:00:00),
            primary_address: Some(ClaimAddress {
                address: EmailAddress::new("alice@example.com").unwrap(),
                verified: true,
            }),
            groups: vec![
                GroupSlug {
                    id: GroupId(Uuid::from_u128(1)),
                    slug: "eng".to_owned(),
                },
                GroupSlug {
                    id: GroupId(Uuid::from_u128(2)),
                    slug: "org".to_owned(),
                },
            ],
            roles: vec!["Editor".to_owned()],
        }
    }

    fn settings() -> ClaimSettings {
        ClaimSettings {
            groups_claim: "groups".to_owned(),
            roles_claim: "roles".to_owned(),
            group_filter: Vec::new(),
            profile_in_id_token: false,
        }
    }

    fn scopes(scopes: &[&str]) -> Vec<String> {
        scopes.iter().map(|scope| (*scope).to_owned()).collect()
    }

    #[test]
    fn openid_alone_releases_nothing() {
        let claims = directory_claims(
            &subject(),
            &scopes(&["openid"]),
            &settings(),
            ClaimsTarget::UserInfo,
        );
        assert!(claims.is_empty());
    }

    #[test]
    fn the_profile_scope_releases_the_profile_claims() {
        let claims = directory_claims(
            &subject(),
            &scopes(&["openid", "profile"]),
            &settings(),
            ClaimsTarget::UserInfo,
        );
        assert_eq!(
            Value::Object(claims),
            json!({
                "name": "Alice",
                "preferred_username": "alice",
                "locale": "ja",
                "updated_at": 1_767_225_600,
            })
        );
    }

    #[test]
    fn an_id_token_gets_only_profile_claims_and_only_when_the_client_asks() {
        let all = scopes(&["email", "groups", "openid", "profile", "roles"]);
        let without = directory_claims(&subject(), &all, &settings(), ClaimsTarget::IdToken);
        assert!(without.is_empty());
        let mut with_profile = settings();
        with_profile.profile_in_id_token = true;
        let with = directory_claims(&subject(), &all, &with_profile, ClaimsTarget::IdToken);
        let mut keys: Vec<&str> = with.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["locale", "name", "preferred_username", "updated_at"]);
    }

    #[test]
    fn email_groups_and_roles_go_to_userinfo() {
        let claims = directory_claims(
            &subject(),
            &scopes(&["email", "groups", "openid", "roles"]),
            &settings(),
            ClaimsTarget::UserInfo,
        );
        assert_eq!(
            Value::Object(claims),
            json!({
                "email": "alice@example.com",
                "email_verified": true,
                "groups": ["eng", "org"],
                "roles": ["Editor"],
            })
        );
    }

    #[test]
    fn a_renamed_groups_claim_keeps_only_filtered_groups() {
        let mut renamed = settings();
        renamed.groups_claim = "teams".to_owned();
        renamed.group_filter = vec![Uuid::from_u128(1)];
        let claims = directory_claims(
            &subject(),
            &scopes(&["groups", "openid"]),
            &renamed,
            ClaimsTarget::UserInfo,
        );
        assert_eq!(Value::Object(claims), json!({ "teams": ["eng"] }));
    }

    #[test]
    fn extra_claims_never_replace_reserved_or_present_ones() {
        let mut claims = Map::new();
        claims.insert("groups".to_owned(), json!(["eng"]));
        let extra = json!({ "sub": "someone-else", "groups": [], "department": "R&D" });
        let Value::Object(extra) = extra else {
            unreachable!()
        };
        merge_extra(&mut claims, extra);
        assert_eq!(
            Value::Object(claims),
            json!({ "groups": ["eng"], "department": "R&D" })
        );
    }
}
