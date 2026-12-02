//! `Authenticator`: turns a bearer credential into the [`Caller`] every
//! handler reads.
//!
//! A credential is a session token (`ses_…`) or a service-account secret
//! (`svc_…`). It authenticates only while the session is live or the secret
//! unexpired, its subject is active, and, for a root holder, while
//! `@auth/policy` permits root sign-in ([`PolicyConfig`]). The subject's
//! state comes from the resolver's permission cache, which every write that
//! changes it drops: a suspended member's session fails at once, before the
//! hook that deletes it has run.

use crate::config::PolicyConfig;
use crate::services::secret::{ServiceAccountSecretService, VerifySecret};
use crate::services::session::{ResolveSession, SessionService};
use crate::utils::token::{SERVICE_SECRET_PREFIX, SESSION_PREFIX};
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use membership::services::resolver::PermissionResolver;
use rebac::{AuthMethod, Caller, Subject};
use std::time::SystemTime;
use uuid::Uuid;

/// Authenticates bearer credentials.
#[derive(Clone)]
pub struct Authenticator {
    sessions: SessionService,
    secrets: ServiceAccountSecretService,
    resolver: PermissionResolver,
    config: ConfigLoader,
}

impl Authenticator {
    pub const fn new(
        sessions: SessionService,
        secrets: ServiceAccountSecretService,
        resolver: PermissionResolver,
        config: ConfigLoader,
    ) -> Self {
        Self {
            sessions,
            secrets,
            resolver,
            config,
        }
    }
}

/// Authenticate the credential of an `authorization: Bearer` header.
pub struct Authenticate {
    pub bearer: String,
}

/// Why a credential was rejected. Never told to the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejection {
    /// Not a session token or a service-account secret.
    Malformed,
    /// No live session or unexpired secret has it.
    Unknown,
    /// Its member or service account is not active.
    SubjectInactive,
    /// Its member holds root, and `@auth/policy` forbids root sign-in.
    RootSignInForbidden,
}

/// A credential that did not authenticate.
#[derive(Debug, thiserror::Error)]
pub enum AuthenticateError {
    #[error("the credential was rejected: {0:?}")]
    Rejected(Rejection),
    #[error(transparent)]
    Internal(#[from] base::Error),
}

/// A rejection is `UNAUTHENTICATED` without its reason; any other failure
/// keeps its own status.
impl From<AuthenticateError> for tonic::Status {
    fn from(error: AuthenticateError) -> Self {
        match error {
            AuthenticateError::Rejected(_) => tonic::Status::unauthenticated("invalid credential"),
            AuthenticateError::Internal(error) => error.into(),
        }
    }
}

/// The caller a credential authenticated. The only place outside tests
/// that mints a [`Caller`].
#[allow(clippy::disallowed_methods)]
fn mint(
    subject: Subject,
    credential: Uuid,
    authenticated_at: SystemTime,
    methods: Vec<AuthMethod>,
) -> Caller {
    Caller::new(subject, credential, authenticated_at, methods)
}

impl Authenticator {
    /// The subject, credential, sign-in time and methods `bearer` names.
    async fn credential(
        &self,
        bearer: String,
        now: SystemTime,
    ) -> Result<(Subject, Uuid, SystemTime, Vec<AuthMethod>), AuthenticateError> {
        let unknown = AuthenticateError::Rejected(Rejection::Unknown);
        if bearer.starts_with(SESSION_PREFIX) {
            let session = self
                .sessions
                .process(ResolveSession { token: bearer })
                .await?
                .ok_or(unknown)?;
            Ok((
                Subject::Member(session.member.0),
                session.id,
                session.authenticated_at,
                session.methods,
            ))
        } else if bearer.starts_with(SERVICE_SECRET_PREFIX) {
            let secret = self
                .secrets
                .process(VerifySecret { value: bearer })
                .await?
                .ok_or(unknown)?;
            Ok((
                Subject::ServiceAccount(secret.service_account.0),
                secret.id,
                now,
                vec![AuthMethod::ServiceSecret],
            ))
        } else {
            Err(AuthenticateError::Rejected(Rejection::Malformed))
        }
    }
}

impl Processor<Authenticate> for Authenticator {
    type Output = Caller;
    type Error = AuthenticateError;

    // No `err`: rejections are expected, and logged below at `debug`.
    #[tracing::instrument(skip_all)]
    async fn process(&self, input: Authenticate) -> Result<Caller, AuthenticateError> {
        let now = SystemTime::now();
        let result = async {
            let (subject, credential, authenticated_at, methods) =
                self.credential(input.bearer, now).await?;
            let authz = self.resolver.authz(subject, now).await?;
            if !authz.active {
                return Err(AuthenticateError::Rejected(Rejection::SubjectInactive));
            }
            if authz.root {
                let policy = self
                    .config
                    .process(LoadConfig::<PolicyConfig>::new())
                    .await?;
                if !policy.permit_root_sign_in {
                    return Err(AuthenticateError::Rejected(Rejection::RootSignInForbidden));
                }
            }
            Ok(mint(subject, credential, authenticated_at, methods))
        }
        .await;
        match &result {
            Err(AuthenticateError::Rejected(reason)) => {
                tracing::debug!(?reason, "rejected a credential");
            }
            Err(AuthenticateError::Internal(error)) => {
                tracing::error!(%error, "could not authenticate a credential");
            }
            Ok(_) => {}
        }
        result
    }
}
