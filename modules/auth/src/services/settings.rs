//! `SignInSettingsService`: `@auth/policy` and `@auth/session` as an
//! administrator reads and changes them, with `@auth/upstream`'s redirect
//! URI to show. A change is recorded in the audit log by `base`
//! (`base.config.changed`), naming the caller.

use crate::config::{PolicyConfig, SessionConfig, UpstreamConfig};
use crate::permissions::{ReadSignInSettings, WriteSignInSettings};
use crate::utils::method::{SignInMethod, second_factor_satisfied};
use base::Error;
use base::services::config::{ConfigLoader, ConfigUpdater, LoadConfig, UpdateConfig};
use itertools::Itertools;
use kanau::processor::Processor;
use membership::entities::db::role::RoleId;
use membership::services::access::{Allowed, Guard};
use membership::services::query::{MembershipQueryService, RolesExist};
use membership::services::resolver::PermissionResolver;
use rebac::{Caller, Organization};
use std::time::SystemTime;

/// The caller may read the sign-in settings.
pub type ReadSettingsGuard = Guard<Organization, Allowed<ReadSignInSettings, Organization>>;
/// The caller may change the sign-in settings.
pub type WriteSettingsGuard = Guard<Organization, Allowed<WriteSignInSettings, Organization>>;

/// The shortest idle lifetime accepted: a cached session is not checked
/// again sooner.
const MIN_IDLE_LIFETIME_SECS: u64 = 60;

/// Reads and changes the sign-in settings.
#[derive(Clone)]
pub struct SignInSettingsService {
    config: ConfigLoader,
    updater: ConfigUpdater,
    membership: MembershipQueryService,
    resolver: PermissionResolver,
}

impl SignInSettingsService {
    pub const fn new(
        config: ConfigLoader,
        updater: ConfigUpdater,
        membership: MembershipQueryService,
        resolver: PermissionResolver,
    ) -> Self {
        Self {
            config,
            updater,
            membership,
            resolver,
        }
    }
}

/// The sign-in settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInSettings {
    pub policy: PolicyConfig,
    pub session: SessionConfig,
    /// `@auth/upstream`'s redirect URI, to register with each provider.
    pub upstream_redirect_uri: String,
}

/// Read the sign-in settings.
pub struct GetSignInSettings {
    pub guard: ReadSettingsGuard,
}

/// Replace `@auth/policy`. `InvalidInput` for a policy [`valid_policy`]
/// refuses or naming a role that doesn't exist; `PermissionsDenied` for
/// changing `permit_root_sign_in` without holding root.
pub struct UpdateSignInPolicy {
    pub guard: WriteSettingsGuard,
    pub policy: PolicyConfig,
}

/// Replace `@auth/session`. `InvalidInput` unless [`valid_lifetimes`].
pub struct UpdateSessionLifetimes {
    pub guard: WriteSettingsGuard,
    pub session: SessionConfig,
}

/// Whether `policy` lets members sign in: every method listed once, one
/// that begins a sign-in, one that enrols an invited member's first
/// credential, a second factor whenever one is required, and a passkey
/// when every member needs a second factor (the only one an invited member
/// can enrol with then).
pub fn valid_policy(policy: &PolicyConfig) -> bool {
    let methods = &policy.methods;
    methods.iter().all_unique()
        && methods.iter().any(|method| !method.second_factor_only())
        && methods.iter().any(|method| method.enrols())
        && (!(policy.require_second_factor || !policy.second_factor_roles.is_empty())
            || second_factor_satisfied(methods))
        && (!policy.require_second_factor || methods.contains(&SignInMethod::Passkey))
}

/// Whether `session`'s lifetimes are usable: an idle lifetime of at least
/// a minute and no longer than the absolute one.
pub const fn valid_lifetimes(session: &SessionConfig) -> bool {
    MIN_IDLE_LIFETIME_SECS <= session.idle_lifetime_secs
        && session.idle_lifetime_secs <= session.absolute_lifetime_secs
}

impl SignInSettingsService {
    async fn policy(&self) -> Result<PolicyConfig, Error> {
        self.config.process(LoadConfig::<PolicyConfig>::new()).await
    }

    async fn session(&self) -> Result<SessionConfig, Error> {
        self.config
            .process(LoadConfig::<SessionConfig>::new())
            .await
    }

    async fn upstream_redirect_uri(&self) -> Result<String, Error> {
        Ok(self
            .config
            .process(LoadConfig::<UpstreamConfig>::new())
            .await?
            .redirect_uri)
    }

    async fn write<T: base::ModuleConfig>(&self, value: T, caller: &Caller) -> Result<(), Error> {
        self.updater
            .process(UpdateConfig {
                value,
                by: Some(caller.clone()),
            })
            .await
    }
}

impl Processor<GetSignInSettings> for SignInSettingsService {
    type Output = SignInSettings;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: GetSignInSettings) -> Result<SignInSettings, Error> {
        Ok(SignInSettings {
            policy: self.policy().await?,
            session: self.session().await?,
            upstream_redirect_uri: self.upstream_redirect_uri().await?,
        })
    }
}

impl Processor<UpdateSignInPolicy> for SignInSettingsService {
    type Output = SignInSettings;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: UpdateSignInPolicy) -> Result<SignInSettings, Error> {
        let policy = input.policy;
        if !valid_policy(&policy) {
            return Err(Error::InvalidInput);
        }
        let roles_exist = self
            .membership
            .process(RolesExist {
                roles: policy
                    .second_factor_roles
                    .iter()
                    .copied()
                    .map(RoleId)
                    .collect(),
            })
            .await?;
        if !roles_exist {
            return Err(Error::InvalidInput);
        }
        let caller = &input.guard.subject().caller;
        if policy.permit_root_sign_in != self.policy().await?.permit_root_sign_in
            && !self
                .resolver
                .authz(caller.subject(), SystemTime::now())
                .await?
                .root
        {
            return Err(Error::PermissionsDenied);
        }
        self.write(policy.clone(), caller).await?;
        Ok(SignInSettings {
            policy,
            session: self.session().await?,
            upstream_redirect_uri: self.upstream_redirect_uri().await?,
        })
    }
}

impl Processor<UpdateSessionLifetimes> for SignInSettingsService {
    type Output = SignInSettings;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: UpdateSessionLifetimes) -> Result<SignInSettings, Error> {
        let session = input.session;
        if !valid_lifetimes(&session) {
            return Err(Error::InvalidInput);
        }
        self.write(session, &input.guard.subject().caller).await?;
        Ok(SignInSettings {
            policy: self.policy().await?,
            session,
            upstream_redirect_uri: self.upstream_redirect_uri().await?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SignInMethod::{EmailCode, Passkey, Password, RecoveryCode, Totp};
    use uuid::Uuid;

    fn policy(methods: &[SignInMethod]) -> PolicyConfig {
        PolicyConfig {
            methods: methods.to_vec(),
            ..PolicyConfig::default()
        }
    }

    #[test]
    fn the_default_policy_is_valid() {
        assert!(valid_policy(&PolicyConfig::default()));
    }

    #[test]
    fn a_policy_needs_a_method_that_begins_and_one_that_enrols() {
        assert!(valid_policy(&policy(&[Password])));
        // Nothing begins a sign-in.
        assert!(!valid_policy(&policy(&[Totp, RecoveryCode])));
        assert!(!valid_policy(&policy(&[])));
        // Nobody invited can enrol.
        assert!(!valid_policy(&policy(&[EmailCode])));
    }

    #[test]
    fn a_method_is_listed_once() {
        assert!(!valid_policy(&policy(&[Password, Totp, Password])));
    }

    #[test]
    fn a_required_second_factor_must_be_offered() {
        let by_role = |methods: &[SignInMethod]| PolicyConfig {
            second_factor_roles: vec![Uuid::now_v7()],
            ..policy(methods)
        };
        assert!(!valid_policy(&by_role(&[Password, EmailCode])));
        assert!(valid_policy(&by_role(&[Password, Totp])));
        assert!(valid_policy(&by_role(&[Passkey])));

        let everyone = |methods: &[SignInMethod]| PolicyConfig {
            require_second_factor: true,
            ..policy(methods)
        };
        // Without a passkey, an invited member could enrol no first
        // credential that satisfies it.
        assert!(!valid_policy(&everyone(&[Password, Totp])));
        assert!(valid_policy(&everyone(&[Passkey, Password, Totp])));
    }

    #[test]
    fn the_idle_lifetime_is_a_minute_to_the_absolute_one() {
        let lifetimes = |idle, absolute| SessionConfig {
            idle_lifetime_secs: idle,
            absolute_lifetime_secs: absolute,
        };
        assert!(valid_lifetimes(&lifetimes(60, 60)));
        assert!(valid_lifetimes(&SessionConfig::default()));
        assert!(!valid_lifetimes(&lifetimes(59, 3_600)));
        assert!(!valid_lifetimes(&lifetimes(3_601, 3_600)));
    }
}
