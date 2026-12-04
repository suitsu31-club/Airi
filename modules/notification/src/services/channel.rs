//! Channels: the ways a notice reaches a person.
//!
//! A channel is a [`Processor`] over a [`ChannelDelivery`] with a stable
//! [`KEY`](Channel::KEY). `app-server` fixes the set of channels at compile
//! time as a tuple ([`ChannelSet`]); every kind delivered through the set
//! implements [`Render`] for each channel in it.
//!
//! [`Deliver`](crate::services::deliver::Deliver) picks the channels of each
//! recipient with a [`ChannelSelection`]: the kind's default channels,
//! except where the recipient chose otherwise for the kind's category
//! (`notification.preference`); a mandatory kind ignores those choices.
//!
//! For each recipient and selected channel, [`deliver_on`]:
//!
//! 1. inserts a `notification.delivery` row under the delivery key, or gets
//!    the existing one, and stops if it is not pending;
//! 2. renders the message and stores it in the row, unless one is stored;
//! 3. hands the stored message to the channel, then marks the row `done`
//!    (or `skipped`).
//!
//! A retry after the channel succeeded resends the same stored message, so
//! the channel's own deduplication holds.

use crate::entities::db::delivery::{
    DeliveryKey, DeliveryStatus, FinishDelivery, InsertDelivery, StoreDeliveryMessage,
    StoredMessage,
};
use crate::entities::db::preference::PreferenceEntity;
use crate::services::kind::{NotificationKind, Render, RenderContext};
use anyhow::anyhow;
use base::Error;
use kanau::processor::Processor;
use membership::services::query::Recipient;
use serde::Serialize;
use serde::de::DeserializeOwned;
use time::PrimitiveDateTime;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};

pub use crate::entities::db::delivery::DeliveryId;

/// The stable name of a channel, stored in `notification.delivery.channel`
/// (and in preference and inbox rows).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChannelKey(pub &'static str);

/// A way of reaching a person. It also implements
/// `Processor<ChannelDelivery<Self::Message>, Output = ChannelOutcome, Error = base::Error>`.
pub trait Channel: Clone + Send + Sync + 'static {
    const KEY: ChannelKey;
    /// What a kind renders to for this channel. Stored as JSON before it is
    /// sent.
    type Message: Serialize + DeserializeOwned + Send + Sync + 'static;
}

/// One delivery, handed to a channel. The same on every retry, except
/// `recipient`, which is read at delivery time.
#[derive(Debug)]
pub struct ChannelDelivery<M> {
    pub delivery_id: DeliveryId,
    /// `NotificationKind::KEY` of the notice.
    pub kind: &'static str,
    /// The delivery row's `created_at` (UTC).
    pub requested_at: PrimitiveDateTime,
    pub subject: rebac::Subject,
    pub recipient: Recipient,
    pub message: M,
}

/// What a channel did with a delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelOutcome {
    Delivered,
    /// Nowhere to deliver (e.g. no usable address). Recorded, never retried.
    Skipped,
}

/// One recipient's notice, as [`Deliver`](crate::services::deliver::Deliver)
/// hands it to the channel set. Built only in this crate.
pub struct Notice<'a, K> {
    pub(crate) db: &'a Db<PgSource, ReadWrite>,
    pub(crate) kind: &'a K,
    pub(crate) identity: &'a [u8],
    pub(crate) subject: rebac::Subject,
    pub(crate) recipient: &'a Recipient,
    pub(crate) cx: &'a RenderContext,
}

/// The channels one recipient gets one notice on.
#[derive(Debug, Clone, Copy)]
pub struct ChannelSelection<'a> {
    defaults: &'static [ChannelKey],
    choices: &'a [PreferenceEntity],
}

impl<'a> ChannelSelection<'a> {
    /// For a kind with `defaults` as its default channels. `choices` are the
    /// recipient's preferences for the kind's category; a `mandatory` kind
    /// ignores them.
    pub fn new(
        mandatory: bool,
        defaults: &'static [ChannelKey],
        choices: &'a [PreferenceEntity],
    ) -> Self {
        Self {
            defaults,
            choices: if mandatory { &[] } else { choices },
        }
    }

    /// Whether the notice goes out on `channel`: as the recipient chose for
    /// it, otherwise as the kind's defaults say.
    pub fn includes(&self, channel: ChannelKey) -> bool {
        self.choices
            .iter()
            .find(|choice| choice.channel == channel.0)
            .map_or_else(|| self.defaults.contains(&channel), |choice| choice.enabled)
    }
}

/// The keys of a channel set, in tuple order: every channel a recipient can
/// choose.
pub trait ChannelKeys {
    const KEYS: &'static [ChannelKey];
}

/// The channels `app-server` delivers on: a tuple of 1 to 4 channels, e.g.
/// `(EmailChannel,)`.
pub trait ChannelSet<K: NotificationKind>: ChannelKeys + Clone + Send + Sync + 'static {
    /// Deliver on each channel `selection` includes, in tuple order; stops
    /// at the first error.
    fn deliver(
        &self,
        notice: &Notice<'_, K>,
        selection: &ChannelSelection<'_>,
    ) -> impl Future<Output = Result<(), Error>> + Send;
}

macro_rules! channel_set {
    ($($channel:ident $index:tt),+) => {
        impl<$($channel: Channel),+> ChannelKeys for ($($channel,)+) {
            const KEYS: &'static [ChannelKey] = &[$(<$channel as Channel>::KEY),+];
        }

        impl<K, $($channel),+> ChannelSet<K> for ($($channel,)+)
        where
            K: NotificationKind $(+ Render<$channel>)+,
            $(
                $channel: Channel
                    + Processor<
                        ChannelDelivery<<$channel as Channel>::Message>,
                        Output = ChannelOutcome,
                        Error = Error,
                    >,
            )+
        {
            async fn deliver(
                &self,
                notice: &Notice<'_, K>,
                selection: &ChannelSelection<'_>,
            ) -> Result<(), Error> {
                $(
                    if selection.includes(<$channel as Channel>::KEY) {
                        deliver_on::<K, $channel>(notice, &self.$index).await?;
                    }
                )+
                Ok(())
            }
        }
    };
}

channel_set!(A 0);
channel_set!(A 0, B 1);
channel_set!(A 0, B 1, C 2);
channel_set!(A 0, B 1, C 2, D 3);

/// Deliver `notice` on `channel` at most once (see the module doc).
async fn deliver_on<K, C>(notice: &Notice<'_, K>, channel: &C) -> Result<(), Error>
where
    K: Render<C>,
    C: Channel + Processor<ChannelDelivery<C::Message>, Output = ChannelOutcome, Error = Error>,
{
    let key = DeliveryKey::derive(K::KEY, notice.identity, notice.subject, C::KEY.0);
    let row = notice
        .db
        .process(InsertDelivery {
            id: DeliveryId::generate(),
            key,
            kind: K::KEY,
            subject: notice.subject,
            channel: C::KEY.0,
        })
        .await?;
    if row.status != DeliveryStatus::Pending {
        return Ok(());
    }

    let stored = match row.message {
        Some(stored) => stored,
        None => {
            let rendered = <K as Render<C>>::render(notice.kind, notice.cx)?;
            let json = serde_json::to_value(&rendered).map_err(serde_error)?;
            notice
                .db
                .process(StoreDeliveryMessage {
                    id: row.id,
                    message: StoredMessage(json),
                })
                .await?
        }
    };
    let message: C::Message = serde_json::from_value(stored.0).map_err(serde_error)?;

    let outcome = channel
        .process(ChannelDelivery {
            delivery_id: row.id,
            kind: K::KEY,
            requested_at: row.created_at,
            subject: notice.subject,
            recipient: notice.recipient.clone(),
            message,
        })
        .await?;
    let status = match outcome {
        ChannelOutcome::Delivered => DeliveryStatus::Done,
        ChannelOutcome::Skipped => DeliveryStatus::Skipped,
    };
    notice
        .db
        .process(FinishDelivery { id: row.id, status })
        .await?;
    Ok(())
}

/// A message that doesn't (de)serialize can never be sent.
fn serde_error(error: serde_json::Error) -> Error {
    Error::BusinessPanic(anyhow!("a stored notification message: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use membership::entities::db::subject::{SubjectId, SubjectKind};
    use uuid::Uuid;

    const EMAIL: ChannelKey = ChannelKey("email");
    const INBOX: ChannelKey = ChannelKey("inbox");

    fn choice(channel: ChannelKey, enabled: bool) -> PreferenceEntity {
        PreferenceEntity {
            subject_id: SubjectId(Uuid::from_u128(1)),
            subject_kind: SubjectKind::Member,
            category: "membership".to_owned(),
            channel: channel.0.to_owned(),
            enabled,
            updated_at: PrimitiveDateTime::MIN,
        }
    }

    #[test]
    fn without_choices_the_defaults_apply() {
        let selection = ChannelSelection::new(false, &[EMAIL], &[]);
        assert!(selection.includes(EMAIL));
        assert!(!selection.includes(INBOX));
    }

    #[test]
    fn a_choice_turns_a_channel_off_or_on() {
        let choices = [choice(EMAIL, false), choice(INBOX, true)];
        let selection = ChannelSelection::new(false, &[EMAIL], &choices);
        assert!(!selection.includes(EMAIL));
        assert!(selection.includes(INBOX));
    }

    #[test]
    fn a_mandatory_kind_ignores_choices() {
        let choices = [choice(EMAIL, false), choice(INBOX, true)];
        let selection = ChannelSelection::new(true, &[EMAIL], &choices);
        assert!(selection.includes(EMAIL));
        assert!(!selection.includes(INBOX));
    }
}
