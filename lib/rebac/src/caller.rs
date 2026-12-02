//! Who is asking: the authenticated subject behind a request.

use std::time::SystemTime;
use uuid::Uuid;

/// Something that can act and be granted access: a member (a person) or a
/// service account (a machine).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Subject {
    Member(Uuid),
    ServiceAccount(Uuid),
}

impl Subject {
    /// The member or service account ID.
    pub const fn id(self) -> Uuid {
        match self {
            Self::Member(id) | Self::ServiceAccount(id) => id,
        }
    }
}

/// How the caller proved who they are, one entry per factor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuthMethod {
    Password,
    Totp,
    RecoveryCode,
    Passkey,
    EmailCode,
    MagicLink,
    /// Signed in through an upstream identity provider.
    Upstream,
    /// A service account's secret.
    ServiceSecret,
}

/// The authenticated subject behind a request.
///
/// Only the authentication path (`auth`'s `Authenticator`) mints one, and
/// puts it in the request extensions; handlers read it and prove checks
/// with it. The fields are private so a `Caller` can't be assembled or
/// changed elsewhere, and the workspace `clippy.toml` disallows
/// [`Caller::new`] outside call sites marked
/// `#[allow(clippy::disallowed_methods)]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    subject: Subject,
    credential: Uuid,
    authenticated_at: SystemTime,
    methods: Vec<AuthMethod>,
}

impl Caller {
    /// A caller authenticated as `subject` with the credential (session or
    /// service secret) `credential`, at `authenticated_at`, by `methods`.
    ///
    /// Only the authentication path (`auth`'s `Authenticator`) and tests
    /// mint a `Caller`; every other call site is rejected by
    /// `clippy::disallowed_methods`.
    pub fn new(
        subject: Subject,
        credential: Uuid,
        authenticated_at: SystemTime,
        methods: Vec<AuthMethod>,
    ) -> Self {
        Self {
            subject,
            credential,
            authenticated_at,
            methods,
        }
    }

    /// Who is calling.
    pub const fn subject(&self) -> Subject {
        self.subject
    }

    /// The session or service secret the call was authenticated with.
    pub const fn credential(&self) -> Uuid {
        self.credential
    }

    /// When the credential was issued.
    pub const fn authenticated_at(&self) -> SystemTime {
        self.authenticated_at
    }

    /// The factors the caller authenticated with.
    pub fn methods(&self) -> &[AuthMethod] {
        &self.methods
    }
}
