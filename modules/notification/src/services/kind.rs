//! Kinds: the typed notices `notification` delivers.
//!
//! A kind is a Rust type a hook builds from its source event. It declares
//! what makes one occurrence unique ([`NotificationKind::identity`]), its
//! category and default channels, and, per channel, how it renders
//! ([`Render`]).

use crate::services::channel::{Channel, ChannelKey};
use crate::utils::locale::Locale;
use uuid::Uuid;

/// What a recipient can turn on or off per channel (#14). The names are
/// stable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    /// Sign-in codes, lockouts, credential changes.
    Security,
    /// Memberships, invitations, join requests.
    Membership,
    /// Notices for administrators.
    Administration,
}

impl Category {
    /// Every category, in the order a recipient sees them.
    pub const ALL: [Self; 3] = [Self::Security, Self::Membership, Self::Administration];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Security => "security",
            Self::Membership => "membership",
            Self::Administration => "administration",
        }
    }
}

/// The fields that make one occurrence of a kind unique, in a fixed order.
/// Each value is length-prefixed or fixed-width, so two field lists can't
/// encode to the same bytes.
#[derive(Debug, Default)]
pub struct Identity(Vec<u8>);

impl Identity {
    pub fn push_str(&mut self, value: &str) -> &mut Self {
        self.push_bytes(value.as_bytes())
    }

    pub fn push_bytes(&mut self, value: &[u8]) -> &mut Self {
        self.0
            .extend_from_slice(&(value.len() as u64).to_le_bytes());
        self.0.extend_from_slice(value);
        self
    }

    pub fn push_uuid(&mut self, value: Uuid) -> &mut Self {
        self.0.extend_from_slice(value.as_bytes());
        self
    }

    pub fn push_i64(&mut self, value: i64) -> &mut Self {
        self.0.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// One kind of notice, built by a hook from its source event.
pub trait NotificationKind: Send + Sync + 'static {
    /// Unique among all kinds and never changed: hashed into delivery keys
    /// and stored in `notification.delivery.kind`. `<module>.<name>`, e.g.
    /// `membership.expiring`.
    const KEY: &'static str;
    const CATEGORY: Category;
    /// Ignores the recipient's preferences (#14).
    const MANDATORY: bool;
    /// The channels it goes out on. A key with no channel in `app-server`'s
    /// set is skipped.
    const DEFAULT_CHANNELS: &'static [ChannelKey];

    /// Write the fields of the source event that make this occurrence
    /// unique (e.g. an invitation ID; a membership ID and `valid_until`).
    fn identity(&self, identity: &mut Identity);
}

/// What templates see besides the kind.
#[derive(Debug, Clone)]
pub struct RenderContext {
    pub locale: Locale,
    pub site_name: String,
    /// The recipient's display name; `None` for an invited member without
    /// one.
    pub recipient_name: Option<String>,
}

/// How channel `C` shows a kind.
pub trait Render<C: Channel>: NotificationKind {
    fn render(&self, cx: &RenderContext) -> Result<C::Message, base::Error>;
}
