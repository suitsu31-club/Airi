//! Business logic: sessions ([`session`]), service-account secrets
//! ([`secret`]), authenticating a bearer credential with either
//! ([`authenticate`]), the flow that signs a member in ([`sign_in`]), and
//! the credentials a member registers and checks in that flow: passkeys
//! ([`passkey`]), passwords ([`password`]), and TOTP with recovery codes
//! ([`totp`]); codes mailed to a member, which sign in and verify contact
//! addresses ([`email_code`]); and accounts at upstream providers, with the
//! providers an administrator configures ([`upstream`]). An invited
//! member's first credential activates it ([`enrolment`]). The audit log
//! is read through [`audit`]; administrators change the sign-in policy and
//! session lifetimes through [`settings`].
//!
//! A member changes its credentials only after authenticating within
//! [`STEP_UP_MAX_AGE_SECS`] ([`SteppedUpGuard`]); reading them needs only
//! its own session ([`OwnGuard`]).

pub mod audit;
pub mod authenticate;
pub mod email_code;
pub mod enrolment;
pub mod passkey;
pub mod password;
pub mod secret;
pub mod session;
pub mod settings;
pub mod sign_in;
pub mod totp;
pub mod upstream;

use crate::utils::time::utc;
use anyhow::anyhow;
use base::Error;
use membership::services::access::{Guard, MemberObject};
use membership::services::resolver::PermissionResolver;
use rebac::{AuthenticatedWithin, IsSelf};
use std::time::SystemTime;
use time::PrimitiveDateTime;
use wakuwaku::proof::And;

/// How recently a member must have authenticated to change a credential.
pub const STEP_UP_MAX_AGE_SECS: u64 = 300;

type Res = PermissionResolver;

/// The caller acts on itself, and authenticated within
/// [`STEP_UP_MAX_AGE_SECS`].
pub type SteppedUp = And<IsSelf<Res>, AuthenticatedWithin<Res, STEP_UP_MAX_AGE_SECS>>;

/// The caller acts on itself.
pub type OwnGuard = Guard<MemberObject, IsSelf<Res>>;
/// A [`SteppedUp`] caller acts on itself.
pub type SteppedUpGuard = Guard<MemberObject, SteppedUp>;

/// Now, in UTC.
fn now_utc() -> Result<PrimitiveDateTime, Error> {
    utc(SystemTime::now()).ok_or_else(|| Error::Io(anyhow!("time out of range")))
}
