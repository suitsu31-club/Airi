//! `Deliver<K>`: the one service every notice goes through.
//!
//! A hook (in `notification` for a core module's event, or in a downstream
//! module for its own kind) builds a kind from its source event and the
//! recipients, and processes [`Deliver`] on [`NotificationService`]. For each
//! recipient it reads the locale and addresses from `membership` and, unless
//! the kind is mandatory, the recipient's preferences for the kind's
//! category; then it delivers the kind once on each selected channel (see
//! [`channel`](crate::services::channel)).

use crate::entities::db::preference::ListCategoryPreferences;
use crate::services::channel::{ChannelSelection, ChannelSet, Notice};
use crate::services::kind::{Identity, NotificationKind, RenderContext};
use crate::utils::locale::Locale;
use base::Error;
use base::config::SiteMetadataConfig;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use membership::services::member::MemberState;
use membership::services::query::{FindRecipient, MembershipQueryService, RecipientState};
use membership::services::service_account::ServiceAccountState;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};

/// Send `kind` to each recipient on its channels. Idempotent: an
/// occurrence (same kind and identity) reaches each recipient on each
/// channel at most once, however often it is delivered.
///
/// A recipient that no longer exists, or is deleted, is skipped.
#[derive(Debug)]
pub struct Deliver<K> {
    pub kind: K,
    pub recipients: Vec<rebac::Subject>,
}

/// Delivers notices. `S` is `app-server`'s channel set.
#[derive(Clone)]
pub struct NotificationService<S> {
    db: Db<PgSource, ReadWrite>,
    membership: MembershipQueryService,
    config: ConfigLoader,
    channels: S,
}

impl<S> NotificationService<S> {
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        membership: MembershipQueryService,
        config: ConfigLoader,
        channels: S,
    ) -> Self {
        Self {
            db,
            membership,
            config,
            channels,
        }
    }
}

impl<K: NotificationKind, S: ChannelSet<K>> Processor<Deliver<K>> for NotificationService<S> {
    type Output = ();
    type Error = Error;

    /// Stops at the first failure; the hook's retry skips the deliveries
    /// that already finished.
    #[tracing::instrument(skip_all, err, fields(kind = K::KEY))]
    async fn process(&self, input: Deliver<K>) -> Result<(), Error> {
        let site = self
            .config
            .process(LoadConfig::<SiteMetadataConfig>::new())
            .await?;
        let mut identity = Identity::default();
        input.kind.identity(&mut identity);

        for subject in input.recipients {
            let Some(recipient) = self.membership.process(FindRecipient { subject }).await? else {
                tracing::info!(
                    kind = K::KEY,
                    ?subject,
                    "skipping a notice to a subject that no longer exists"
                );
                continue;
            };
            if matches!(
                recipient.state,
                RecipientState::Member(MemberState::Deleted)
                    | RecipientState::ServiceAccount(ServiceAccountState::Deleted)
            ) {
                tracing::info!(
                    kind = K::KEY,
                    ?subject,
                    "skipping a notice to a deleted subject"
                );
                continue;
            }
            let choices = if K::MANDATORY {
                Vec::new()
            } else {
                self.db
                    .process(ListCategoryPreferences {
                        subject,
                        category: K::CATEGORY.as_str(),
                    })
                    .await?
            };
            let selection = ChannelSelection::new(K::MANDATORY, K::DEFAULT_CHANNELS, &choices);
            let cx = RenderContext {
                locale: Locale::select(recipient.locale.as_deref(), &site.default_locale),
                site_name: site.site_name.clone(),
                recipient_name: recipient.display_name.clone(),
            };
            let notice = Notice {
                db: &self.db,
                kind: &input.kind,
                identity: identity.as_bytes(),
                subject,
                recipient: &recipient,
                cx: &cx,
            };
            self.channels.deliver(&notice, &selection).await?;
        }
        Ok(())
    }
}
