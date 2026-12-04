//! A recipient's own choice of channels per [`Category`].
//!
//! The categories are the fixed list [`Category::ALL`]: a kind, wherever it
//! is defined, picks one of them. The channels are those of `app-server`'s
//! channel set ([`ChannelKeys::KEYS`](crate::services::channel::ChannelKeys)).
//! [`Deliver`](crate::services::deliver::Deliver) reads the choices; a
//! mandatory kind ignores them.

use crate::entities::db::preference::{
    DeletePreference, ListPreferences, PreferenceEntity, UpsertPreference,
};
use crate::services::channel::ChannelKey;
use crate::services::kind::Category;
use base::Error;
use kanau::processor::Processor;
use membership::services::access::{Guard, SubjectObject};
use membership::services::resolver::PermissionResolver;
use rebac::IsSelf;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};

/// Reads and changes the caller's own preferences.
#[derive(Clone)]
pub struct PreferenceService {
    db: Db<PgSource, ReadWrite>,
    channels: &'static [ChannelKey],
}

impl PreferenceService {
    /// `channels`: the keys of `app-server`'s channel set.
    pub const fn new(db: Db<PgSource, ReadWrite>, channels: &'static [ChannelKey]) -> Self {
        Self { db, channels }
    }
}

/// One channel of one category, as the recipient chose it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelChoice {
    pub channel: ChannelKey,
    /// `None`: each kind of the category uses its default channels.
    pub enabled: Option<bool>,
}

/// Every channel of one category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryChoices {
    pub category: Category,
    pub channels: Vec<ChannelChoice>,
}

/// The caller's preferences: every category, each with every channel.
pub struct GetPreferences {
    pub guard: Guard<SubjectObject, IsSelf<PermissionResolver>>,
}

/// Turn `channel` on or off for `category`, or (`enabled: None`) back to
/// each kind's default. `InvalidInput` for a channel `app-server` doesn't
/// deliver on.
pub struct SetPreference {
    pub guard: Guard<SubjectObject, IsSelf<PermissionResolver>>,
    pub category: Category,
    pub channel: String,
    pub enabled: Option<bool>,
}

impl Processor<GetPreferences> for PreferenceService {
    type Output = Vec<CategoryChoices>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: GetPreferences) -> Result<Vec<CategoryChoices>, Error> {
        let subject = input.guard.subject().object.0;
        let rows = self.db.process(ListPreferences { subject }).await?;
        Ok(Category::ALL
            .into_iter()
            .map(|category| CategoryChoices {
                category,
                channels: self
                    .channels
                    .iter()
                    .map(|&channel| ChannelChoice {
                        channel,
                        enabled: chosen(&rows, category, channel),
                    })
                    .collect(),
            })
            .collect())
    }
}

impl Processor<SetPreference> for PreferenceService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: SetPreference) -> Result<(), Error> {
        let subject = input.guard.subject().object.0;
        let channel = self
            .channels
            .iter()
            .find(|channel| channel.0 == input.channel)
            .ok_or(Error::InvalidInput)?
            .0;
        let category = input.category.as_str();
        match input.enabled {
            Some(enabled) => {
                self.db
                    .process(UpsertPreference {
                        subject,
                        category,
                        channel,
                        enabled,
                    })
                    .await?;
            }
            None => {
                self.db
                    .process(DeletePreference {
                        subject,
                        category,
                        channel,
                    })
                    .await?;
            }
        }
        Ok(())
    }
}

/// What `rows` say about `channel` in `category`.
fn chosen(rows: &[PreferenceEntity], category: Category, channel: ChannelKey) -> Option<bool> {
    rows.iter()
        .find(|row| row.category == category.as_str() && row.channel == channel.0)
        .map(|row| row.enabled)
}
