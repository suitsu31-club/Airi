//! `InteractionService`: what a browser must pass before an application
//! gets an answer about its member, whichever protocol asked. The OIDC
//! authorization endpoint and SAML sign-on both go through it, so sign-in
//! and the application's access rule behave the same for both.

use crate::entities::db::application::ApplicationId;
use crate::services::application_resource;
use crate::utils::time::instant_unix_ms;
use auth::services::authenticate::{Authenticate, AuthenticateError, Authenticator};
use base::Error;
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::services::access_rule::{AccessDecision, CheckAccess, ResourceAccessService};
use rebac::{AuthMethod, Caller, Subject};
use std::time::SystemTime;
use uuid::Uuid;

/// What a request demands of the member's sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignInDemand {
    /// The member must have authenticated after the request was made
    /// (OIDC `prompt=login`, SAML `ForceAuthn`).
    pub force: bool,
    /// The longest time since the member last authenticated, in seconds.
    pub max_age_secs: Option<u64>,
    /// When the request was made, in Unix milliseconds.
    pub since_unix_ms: i64,
}

/// The member's session, as a request sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFacts {
    pub member: Uuid,
    pub session: Uuid,
    /// When the member last authenticated, in Unix milliseconds.
    pub authenticated_at_ms: i64,
    pub methods: Vec<AuthMethod>,
}

/// Whether the member must sign in (again) before a request with `demand`
/// goes on: there is no session; or the demand forces it and they last
/// authenticated before the request was made; or its maximum age has passed
/// since they last authenticated.
pub fn needs_sign_in(session: Option<&SessionFacts>, demand: &SignInDemand, now_ms: i64) -> bool {
    let Some(session) = session else {
        return true;
    };
    let stale_login = demand.force && session.authenticated_at_ms < demand.since_unix_ms;
    let too_old = demand.max_age_secs.is_some_and(|max_age| {
        let max_age_ms = i64::try_from(max_age)
            .unwrap_or(i64::MAX)
            .saturating_mul(1000);
        now_ms.saturating_sub(session.authenticated_at_ms) > max_age_ms
    });
    stale_login || too_old
}

/// The member a caller is; `None` for a service account.
pub fn member_of(caller: &Caller) -> Option<Uuid> {
    match caller.subject() {
        Subject::Member(id) => Some(id),
        Subject::ServiceAccount(_) => None,
    }
}

/// The member's session behind the session token of the browser's session
/// cookie, if it authenticates one.
pub struct BrowserSession {
    pub session_token: Option<String>,
}

/// Decide whether the browser's `caller` may go on to `application` under
/// `demand`.
pub struct Admit {
    pub application: ApplicationId,
    pub demand: SignInDemand,
    pub caller: Option<Caller>,
}

/// What [`Admit`] decided.
pub enum Admission {
    /// The member must sign in (again).
    SignIn,
    /// The application's access rule does not admit the member.
    Denied,
    /// The member is signed in as the request needs, and admitted.
    Admitted { caller: Caller, member: Uuid },
}

/// The sign-in and access gate in front of every application.
#[derive(Clone)]
pub struct InteractionService {
    authenticator: Authenticator,
    access: ResourceAccessService,
}

impl InteractionService {
    pub const fn new(authenticator: Authenticator, access: ResourceAccessService) -> Self {
        Self {
            authenticator,
            access,
        }
    }
}

impl Processor<BrowserSession> for InteractionService {
    type Output = Option<Caller>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: BrowserSession) -> Result<Option<Caller>, Error> {
        let Some(bearer) = input.session_token else {
            return Ok(None);
        };
        match self.authenticator.process(Authenticate { bearer }).await {
            Ok(caller) => Ok(member_of(&caller).is_some().then_some(caller)),
            Err(AuthenticateError::Rejected(_)) => Ok(None),
            Err(AuthenticateError::Internal(error)) => Err(error),
        }
    }
}

impl Processor<Admit> for InteractionService {
    type Output = Admission;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: Admit) -> Result<Admission, Error> {
        let Some((caller, facts)) = input.caller.and_then(|caller| {
            let facts = SessionFacts {
                member: member_of(&caller)?,
                session: caller.credential(),
                authenticated_at_ms: instant_unix_ms(caller.authenticated_at()),
                methods: caller.methods().to_vec(),
            };
            Some((caller, facts))
        }) else {
            return Ok(Admission::SignIn);
        };
        if needs_sign_in(
            Some(&facts),
            &input.demand,
            instant_unix_ms(SystemTime::now()),
        ) {
            return Ok(Admission::SignIn);
        }
        let decision = self
            .access
            .process(CheckAccess {
                member: MemberId(facts.member),
                resource: application_resource(input.application),
            })
            .await?;
        Ok(match decision {
            AccessDecision::Deny(_) => Admission::Denied,
            AccessDecision::Allow(_) => Admission::Admitted {
                caller,
                member: facts.member,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demand() -> SignInDemand {
        SignInDemand {
            force: false,
            max_age_secs: None,
            since_unix_ms: 1_000_000,
        }
    }

    fn session(authenticated_at_ms: i64) -> SessionFacts {
        SessionFacts {
            member: Uuid::nil(),
            session: Uuid::nil(),
            authenticated_at_ms,
            methods: vec![AuthMethod::Passkey],
        }
    }

    #[test]
    fn sign_in_is_needed_without_a_session_and_when_forced() {
        let mut demand = demand();
        assert!(needs_sign_in(None, &demand, 1_000_000));
        assert!(!needs_sign_in(Some(&session(999_999)), &demand, 1_000_000));
        demand.force = true;
        assert!(needs_sign_in(Some(&session(999_999)), &demand, 1_000_000));
        assert!(!needs_sign_in(
            Some(&session(1_000_000)),
            &demand,
            1_000_001
        ));
    }

    #[test]
    fn sign_in_is_needed_once_max_age_passed() {
        let mut demand = demand();
        demand.max_age_secs = Some(60);
        assert!(!needs_sign_in(Some(&session(0)), &demand, 60_000));
        assert!(needs_sign_in(Some(&session(0)), &demand, 60_001));
        demand.max_age_secs = Some(u64::MAX);
        assert!(!needs_sign_in(Some(&session(i64::MIN)), &demand, i64::MAX));
    }
}
