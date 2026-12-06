//! `ForwardAuthService`: forward-auth, for reverse proxies (Caddy, Traefik,
//! nginx) in front of applications without OIDC.
//!
//! A reverse proxy asks [`Verify`] about every request to a host an
//! application of protocol `proxy` protects. The session cookie is the web
//! origin's, which browsers never send to a protected host, so each host
//! keeps a cookie of its own, set through a redirect handshake:
//!
//! 1. A browser navigation without a valid cookie is sent to
//!    `/forward-auth?rd=<url>&state=<state>` on the web origin
//!    ([`FORWARD_AUTH_PAGE`]); the host keeps `state` in a cookie.
//! 2. That page calls [`BeginForwardAuth`] with the browser's session: it
//!    sends the browser to sign in, to [`DENIED_PAGE`] when the
//!    application's access rule refuses the member, or back to the host's
//!    [`CALLBACK_PATH`] with a code bound to the session and to `state`.
//! 3. The proxy passes the callback to [`Verify`] too: it redeems the code
//!    if the browser holds the same `state`, and answers with a grant for
//!    the host's cookie and a redirect to `rd`.
//!
//! A grant names the member's session and the application. While the
//! session is live and the rule admits the member, a request with it is
//! allowed, with who the member is ([`ProxyIdentity`]); the decision is
//! cached for [`DECISION_TTL`]. A grant is valid on its own host only, and
//! ends with its session.
//!
//! [`DECISION_TTL`]: crate::entities::redis::forward_auth::DECISION_TTL

use crate::entities::db::application::ApplicationId;
use crate::entities::db::proxy_host::FindProxyHost;
use crate::entities::redis::forward_auth::{
    CODES, DECISIONS, GRANTS, ProxyCode, ProxyDecision, ProxyGrant, ProxyIdentity,
};
use crate::services::application_resource;
use crate::utils::proxy::{HostUrl, handshake_target, requested_url};
use crate::utils::token::{
    self, PROXY_CODE_PREFIX, PROXY_GRANT_PREFIX, PROXY_STATE_PREFIX, TokenHash,
};
use auth::services::session::{KeepSessionAlive, SessionService};
use base::Error;
use base::config::{SiteMetadataConfig, WebOrigin};
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::access_rule::{AccessDecision, CheckAccess, ResourceAccessService};
use membership::services::query::{ClaimSubject, FindClaimSubject, MembershipQueryService};
use rebac::{Caller, Subject};
use std::time::SystemTime;
use url::form_urlencoded;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};

/// The page of the web frontend a handshake begins on; it calls
/// [`BeginForwardAuth`].
pub const FORWARD_AUTH_PAGE: &str = "/forward-auth";
/// The page telling the member the application does not admit them.
pub const DENIED_PAGE: &str = "/forward-auth/denied";
/// The sign-in page of the web frontend.
pub const SIGN_IN_PAGE: &str = "/sign-in";
/// Where a handshake comes back to on every protected host.
pub const CALLBACK_PATH: &str = "/.airi/callback";

/// Answers reverse proxies and runs the handshake.
#[derive(Clone)]
pub struct ForwardAuthService {
    db: Db<PgSource, ReadOnly>,
    redis: RedisDb<ReadWrite>,
    config: ConfigLoader,
    sessions: SessionService,
    access: ResourceAccessService,
    directory: MembershipQueryService,
}

impl ForwardAuthService {
    pub const fn new(
        db: Db<PgSource, ReadOnly>,
        redis: RedisDb<ReadWrite>,
        config: ConfigLoader,
        sessions: SessionService,
        access: ResourceAccessService,
        directory: MembershipQueryService,
    ) -> Self {
        Self {
            db,
            redis,
            config,
            sessions,
            access,
            directory,
        }
    }
}

/// A request a reverse proxy asks about: what it forwarded of it, and the
/// protected host's cookies.
pub struct Verify {
    /// `X-Forwarded-Proto`.
    pub proto: String,
    /// `X-Forwarded-Host`.
    pub host: String,
    /// `X-Forwarded-Uri`: the path and query.
    pub uri: String,
    /// Whether a browser navigates to it, so may be redirected.
    pub navigation: bool,
    /// The grant of the host's cookie, if it holds one.
    pub grant: Option<String>,
    /// The handshake state of the host's cookie, if it holds one.
    pub state: Option<String>,
}

/// What [`Verify`] decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Let the request through, telling the application who the member is.
    Allow(ProxyIdentity),
    /// Send the browser to `location` (the forward-auth page), keeping
    /// `state` in the host's state cookie.
    Handshake { location: String, state: String },
    /// The callback is done: send the browser to `location`, keeping
    /// `grant`, if any, in the host's cookie, and forget the state.
    Callback {
        location: String,
        grant: Option<String>,
    },
    /// No valid grant, and the request is not a navigation.
    Unauthorized,
    /// No application protects the host, or the member's grant is valid
    /// but the application no longer admits them.
    Forbidden,
}

/// The forward-auth page's call: go on with a handshake for the browser's
/// session. `InvalidInput` unless `rd` is a [`handshake_target`] on a
/// protected host and `state` a handshake state.
pub struct BeginForwardAuth {
    pub rd: String,
    pub state: String,
    /// The browser's session, if any.
    pub caller: Option<Caller>,
}

/// Where the browser goes from the forward-auth page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    /// Back to the protected host's callback.
    Callback,
    SignIn,
    AccessDenied,
}

/// Where the browser goes from the forward-auth page: an absolute URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub kind: StepKind,
    pub location: String,
}

/// What became of a grant presented on its host.
enum GrantCheck {
    Allowed(ProxyIdentity),
    /// Valid, but the access rule refuses the member now.
    Denied,
    /// Unknown, expired, for another host, or its session ended.
    Invalid,
}

/// Who `subject` (member `member`) is, as the identity headers say it.
fn identity(member: Uuid, subject: ClaimSubject) -> ProxyIdentity {
    ProxyIdentity {
        member_id: member,
        name: subject.display_name.or_else(|| subject.username.clone()),
        username: subject.username,
        email: subject
            .primary_address
            .filter(|address| address.verified)
            .map(|address| address.address.as_str().to_owned()),
        groups: subject.groups.into_iter().map(|group| group.slug).collect(),
    }
}

/// `path` on `origin` with the query `pairs`.
fn page(origin: &WebOrigin, path: &str, pairs: &[(&str, &str)]) -> String {
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish();
    format!("{}{path}?{query}", origin.as_str())
}

/// The callback on `target`'s host for `code`.
fn callback_location(target: &HostUrl, code: &str) -> String {
    format!(
        "{}://{}{CALLBACK_PATH}?code={code}",
        target.url.scheme(),
        target.host
    )
}

/// The root of `requested`'s host: where a callback that can't finish
/// sends the browser, to begin again.
fn host_root(requested: &HostUrl) -> String {
    format!("{}://{}/", requested.url.scheme(), requested.host)
}

/// The value of the query parameter `name` of `requested`, if any.
fn query_param(requested: &HostUrl, name: &str) -> Option<String> {
    requested
        .url
        .query_pairs()
        .find_map(|(key, value)| (key == name).then(|| value.into_owned()))
}

impl ForwardAuthService {
    async fn web_origin(&self) -> Result<WebOrigin, Error> {
        Ok(self
            .config
            .process(LoadConfig::<SiteMetadataConfig>::new())
            .await?
            .web_origin)
    }

    /// The application protecting `host`, if any.
    async fn application_of(&self, host: &str) -> Result<Option<ApplicationId>, Error> {
        Ok(self
            .db
            .process(FindProxyHost {
                host: host.to_owned(),
            })
            .await?)
    }

    /// Check the grant hashed as `hash`, presented on `host`, and cache
    /// the decision when it is allowed.
    async fn check_grant(&self, hash: &TokenHash, host: &str) -> Result<GrantCheck, Error> {
        let Some(grant) = self.redis.process(GRANTS.get(hash)).await? else {
            return Ok(GrantCheck::Invalid);
        };
        if grant.host != host {
            return Ok(GrantCheck::Invalid);
        }
        let application = ApplicationId(grant.application_id);
        let protected = self.application_of(host).await? == Some(application);
        if !protected
            || !self
                .sessions
                .process(KeepSessionAlive {
                    id: grant.session_id,
                })
                .await?
        {
            self.redis.process(GRANTS.remove(hash)).await?;
            return Ok(GrantCheck::Invalid);
        }
        let member = MemberId(grant.member_id);
        let decision = self
            .access
            .process(CheckAccess {
                member,
                resource: application_resource(application),
            })
            .await?;
        if let AccessDecision::Deny(_) = decision {
            return Ok(GrantCheck::Denied);
        }
        let subject = self
            .directory
            .process(FindClaimSubject {
                member,
                now: SystemTime::now(),
            })
            .await?;
        let Some(subject) = subject else {
            self.redis.process(GRANTS.remove(hash)).await?;
            return Ok(GrantCheck::Invalid);
        };
        let identity = identity(grant.member_id, subject);
        self.redis
            .process(DECISIONS.put(
                hash,
                ProxyDecision {
                    host: host.to_owned(),
                    identity: identity.clone(),
                },
            ))
            .await?;
        // A grant in use stays.
        self.redis.process(GRANTS.put(hash, grant)).await?;
        Ok(GrantCheck::Allowed(identity))
    }

    /// The callback on `requested`'s host: redeem its code for a grant if
    /// the browser holds the state it was issued for.
    async fn callback(&self, requested: &HostUrl, state: Option<String>) -> Result<Verdict, Error> {
        let again = Verdict::Callback {
            location: host_root(requested),
            grant: None,
        };
        let Some(code) =
            query_param(requested, "code").filter(|code| token::is_shaped(code, PROXY_CODE_PREFIX))
        else {
            return Ok(again);
        };
        let hash = token::hash(&code);
        let Some(redeemed) = self.redis.process(CODES.get(&hash)).await? else {
            return Ok(again);
        };
        // Of two redemptions, only the one that removes it goes on.
        if !self.redis.process(CODES.remove(&hash)).await? || redeemed.host != requested.host {
            return Ok(again);
        }
        let same_browser = state
            .filter(|state| token::is_shaped(state, PROXY_STATE_PREFIX))
            .is_some_and(|state| token::hash(&state).0 == redeemed.state_hash);
        if !same_browser {
            return Ok(Verdict::Callback {
                location: redeemed.target,
                grant: None,
            });
        }
        let grant = token::generate(PROXY_GRANT_PREFIX);
        self.redis
            .process(GRANTS.put(
                &token::hash(&grant),
                ProxyGrant {
                    session_id: redeemed.session_id,
                    member_id: redeemed.member_id,
                    application_id: redeemed.application_id,
                    host: redeemed.host,
                },
            ))
            .await?;
        Ok(Verdict::Callback {
            location: redeemed.target,
            grant: Some(grant),
        })
    }
}

impl Processor<Verify> for ForwardAuthService {
    type Output = Verdict;
    type Error = Error;

    /// `InvalidInput` when the forwarded values don't make a URL.
    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: Verify) -> Result<Verdict, Error> {
        let requested =
            requested_url(&input.proto, &input.host, &input.uri).ok_or(Error::InvalidInput)?;
        if requested.url.path() == CALLBACK_PATH {
            return self.callback(&requested, input.state).await;
        }
        if let Some(grant) = input
            .grant
            .filter(|grant| token::is_shaped(grant, PROXY_GRANT_PREFIX))
        {
            let hash = token::hash(&grant);
            if let Some(decision) = self.redis.process(DECISIONS.get(&hash)).await?
                && decision.host == requested.host
            {
                return Ok(Verdict::Allow(decision.identity));
            }
            match self.check_grant(&hash, &requested.host).await? {
                GrantCheck::Allowed(identity) => return Ok(Verdict::Allow(identity)),
                GrantCheck::Denied if !input.navigation => return Ok(Verdict::Forbidden),
                // A navigation goes through the handshake, which ends on
                // the page that tells the member.
                GrantCheck::Denied | GrantCheck::Invalid => {}
            }
        }
        if self.application_of(&requested.host).await?.is_none() {
            return Ok(Verdict::Forbidden);
        }
        if !input.navigation {
            return Ok(Verdict::Unauthorized);
        }
        let state = token::generate(PROXY_STATE_PREFIX);
        let location = page(
            &self.web_origin().await?,
            FORWARD_AUTH_PAGE,
            &[("rd", requested.url.as_str()), ("state", &state)],
        );
        Ok(Verdict::Handshake { location, state })
    }
}

impl Processor<BeginForwardAuth> for ForwardAuthService {
    type Output = Step;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: BeginForwardAuth) -> Result<Step, Error> {
        if !token::is_shaped(&input.state, PROXY_STATE_PREFIX) {
            return Err(Error::InvalidInput);
        }
        let target = handshake_target(&input.rd).ok_or(Error::InvalidInput)?;
        let application = self
            .application_of(&target.host)
            .await?
            .ok_or(Error::InvalidInput)?;
        let web_origin = self.web_origin().await?;
        let member = input
            .caller
            .as_ref()
            .and_then(|caller| match caller.subject() {
                Subject::Member(id) => Some(id),
                Subject::ServiceAccount(_) => None,
            });
        let (Some(caller), Some(member)) = (input.caller, member) else {
            let return_to = format!(
                "{FORWARD_AUTH_PAGE}?{}",
                form_urlencoded::Serializer::new(String::new())
                    .append_pair("rd", &input.rd)
                    .append_pair("state", &input.state)
                    .finish()
            );
            return Ok(Step {
                kind: StepKind::SignIn,
                location: page(&web_origin, SIGN_IN_PAGE, &[("return_to", &return_to)]),
            });
        };
        let decision = self
            .access
            .process(CheckAccess {
                member: MemberId(member),
                resource: application_resource(application),
            })
            .await?;
        if let AccessDecision::Deny(_) = decision {
            return Ok(Step {
                kind: StepKind::AccessDenied,
                location: page(&web_origin, DENIED_PAGE, &[("host", &target.host)]),
            });
        }
        let code = token::generate(PROXY_CODE_PREFIX);
        self.redis
            .process(CODES.put(
                &token::hash(&code),
                ProxyCode {
                    session_id: caller.credential(),
                    member_id: member,
                    application_id: application.0,
                    host: target.host.clone(),
                    state_hash: token::hash(&input.state).0,
                    target: target.url.to_string(),
                },
            ))
            .await?;
        Ok(Step {
            kind: StepKind::Callback,
            location: callback_location(&target, &code),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use membership::entities::db::group::{GroupId, GroupSlug};
    use membership::services::query::ClaimAddress;
    use time::macros::datetime;
    use type_safe_data::mail::EmailAddress;

    fn subject(verified: bool) -> ClaimSubject {
        ClaimSubject {
            username: Some("alice".to_owned()),
            display_name: None,
            locale: None,
            updated_at: datetime!(2026-01-01 00:00:00),
            primary_address: Some(ClaimAddress {
                address: EmailAddress::new("alice@example.com").unwrap(),
                verified,
            }),
            groups: vec![GroupSlug {
                id: GroupId(Uuid::from_u128(1)),
                slug: "eng".to_owned(),
            }],
            roles: vec!["Editor".to_owned()],
        }
    }

    #[test]
    fn the_identity_names_the_member_and_only_a_verified_address() {
        let member = Uuid::from_u128(7);
        let unverified = identity(member, subject(false));
        assert_eq!(
            unverified,
            ProxyIdentity {
                member_id: member,
                username: Some("alice".to_owned()),
                // No display name: the username stands in.
                name: Some("alice".to_owned()),
                email: None,
                groups: vec!["eng".to_owned()],
            }
        );
        let verified = identity(member, subject(true));
        assert_eq!(verified.email.as_deref(), Some("alice@example.com"));
    }

    #[test]
    fn pages_carry_their_query_encoded() {
        let origin = WebOrigin::try_from("https://id.example.com".to_owned()).unwrap();
        assert_eq!(
            page(
                &origin,
                FORWARD_AUTH_PAGE,
                &[
                    ("rd", "https://app.example.com/a?b=c&d"),
                    ("state", "fws_x")
                ]
            ),
            "https://id.example.com/forward-auth?rd=https%3A%2F%2Fapp.example.com%2Fa%3Fb%3Dc%26d&state=fws_x"
        );
    }
}
