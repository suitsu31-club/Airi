//! The in-app inbox: a channel that stores each notice for its recipient,
//! and the service the recipient reads it through.
//!
//! An inbox kind renders a plain-text title and body per locale from askama
//! templates (`templates/<kind>/<locale>/inbox_title.txt` and
//! `inbox_body.txt`), bound to the kind with
//! [`inbox_templates!`](crate::inbox_templates). Nothing is escaped: the
//! client shows the text as text. The body is kept until the retention job
//! deletes it ([`InboxConfig`](crate::config::InboxConfig)), so it must not
//! carry secrets such as sign-in links or codes.

use crate::entities::db::inbox_item::{
    CountUnreadInboxItems, InboxItemEntity, InsertInboxItem, ListInboxItems, MarkAllInboxItemsRead,
    MarkInboxItemRead,
};
use crate::services::channel::{Channel, ChannelDelivery, ChannelKey, ChannelOutcome};
use crate::services::kind::{NotificationKind, Render, RenderContext};
use anyhow::anyhow;
use base::Error;
use kanau::processor::Processor;
use membership::services::access::{Guard, SubjectObject};
use membership::services::page::{Page, PageRequest};
use membership::services::resolver::PermissionResolver;
use rebac::IsSelf;
use serde::{Deserialize, Serialize};
use std::fmt::{self, Debug, Formatter};
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};

/// The key of [`InboxChannel`].
pub const INBOX: ChannelKey = ChannelKey("inbox");

/// A kind's inbox item, stored in the delivery before it is stored in the
/// inbox.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxMessage {
    pub title: String,
    pub body: String,
}

/// Shows only lengths, as the other channels' messages do.
impl Debug for InboxMessage {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("InboxMessage")
            .field("title_len", &self.title.len())
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// A kind's inbox templates. Implement it with
/// [`inbox_templates!`](crate::inbox_templates).
pub trait InboxTemplates {
    /// The item in `cx.locale`.
    fn render_inbox(&self, cx: &RenderContext) -> askama::Result<InboxMessage>;
}

/// A kind shown in the inbox.
pub trait InboxKind: NotificationKind + InboxTemplates {}

impl<K: InboxKind> Render<InboxChannel> for K {
    fn render(&self, cx: &RenderContext) -> Result<InboxMessage, Error> {
        let rendered = self.render_inbox(cx).map_err(|error| {
            Error::BusinessPanic(anyhow!("rendering {} for the inbox: {error}", K::KEY))
        })?;
        Ok(InboxMessage {
            title: rendered.title.trim().to_owned(),
            body: rendered.body.trim().to_owned(),
        })
    }
}

/// Implements [`InboxTemplates`] for a kind from one title template and one
/// body template per locale, both plain text. Paths are relative to the
/// crate's `templates/` directory; templates see the kind as `kind` and the
/// [`RenderContext`] as `cx`.
///
/// ```ignore
/// notification::inbox_templates!(MyKind {
///     En => ("my_kind/en/inbox_title.txt", "my_kind/en/inbox_body.txt"),
///     Ja => ("my_kind/ja/inbox_title.txt", "my_kind/ja/inbox_body.txt"),
/// });
/// ```
///
/// Leaving out a locale fails to compile, and so do a missing template file
/// and a misspelled field. A crate outside `notification` that uses it
/// needs its own `askama = { workspace = true }` dependency and its own
/// `templates/` directory.
#[macro_export]
macro_rules! inbox_templates {
    ($kind:ty { $( $locale:ident => ($title:tt, $body:tt) ),+ $(,)? }) => {
        impl $crate::services::inbox::InboxTemplates for $kind {
            fn render_inbox(
                &self,
                cx: &$crate::services::kind::RenderContext,
            ) -> ::askama::Result<$crate::services::inbox::InboxMessage> {
                match cx.locale {
                    $(
                        $crate::utils::locale::Locale::$locale => {
                            // A template may leave either field unused.
                            #[allow(dead_code)]
                            #[derive(::askama::Template)]
                            #[template(path = $title)]
                            struct Title<'a> {
                                kind: &'a $kind,
                                cx: &'a $crate::services::kind::RenderContext,
                            }

                            #[allow(dead_code)]
                            #[derive(::askama::Template)]
                            #[template(path = $body)]
                            struct Body<'a> {
                                kind: &'a $kind,
                                cx: &'a $crate::services::kind::RenderContext,
                            }

                            Ok($crate::services::inbox::InboxMessage {
                                title: ::askama::Template::render(&Title { kind: self, cx })?,
                                body: ::askama::Template::render(&Body { kind: self, cx })?,
                            })
                        }
                    )+
                }
            }
        }
    };
}

/// Stores notices in `notification.inbox_item`.
#[derive(Clone)]
pub struct InboxChannel {
    db: Db<PgSource, ReadWrite>,
}

impl InboxChannel {
    pub const fn new(db: Db<PgSource, ReadWrite>) -> Self {
        Self { db }
    }
}

impl Channel for InboxChannel {
    const KEY: ChannelKey = INBOX;
    type Message = InboxMessage;
}

impl Processor<ChannelDelivery<InboxMessage>> for InboxChannel {
    type Output = ChannelOutcome;
    type Error = Error;

    /// One item per delivery: a retry after the item was stored stores
    /// nothing.
    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ChannelDelivery<InboxMessage>) -> Result<ChannelOutcome, Error> {
        self.db
            .process(InsertInboxItem {
                id: Uuid::now_v7(),
                delivery_id: input.delivery_id,
                subject: input.subject,
                kind: input.kind,
                title: input.message.title,
                body: input.message.body,
            })
            .await?;
        Ok(ChannelOutcome::Delivered)
    }
}

/// The caller's own inbox.
#[derive(Clone)]
pub struct InboxService {
    db: Db<PgSource, ReadWrite>,
}

impl InboxService {
    pub const fn new(db: Db<PgSource, ReadWrite>) -> Self {
        Self { db }
    }
}

/// One page of the caller's items, newest first.
pub struct ListInbox {
    pub guard: Guard<SubjectObject, IsSelf<PermissionResolver>>,
    pub page: PageRequest,
}

/// How many of the caller's items are unread.
pub struct CountUnread {
    pub guard: Guard<SubjectObject, IsSelf<PermissionResolver>>,
}

/// Mark one of the caller's items read; marking a read item again changes
/// nothing. `NotFound` if the caller has no item `item`.
pub struct MarkRead {
    pub guard: Guard<SubjectObject, IsSelf<PermissionResolver>>,
    pub item: Uuid,
}

/// Mark every unread item of the caller read. Answers how many were unread.
pub struct MarkAllRead {
    pub guard: Guard<SubjectObject, IsSelf<PermissionResolver>>,
}

impl Processor<ListInbox> for InboxService {
    type Output = Page<InboxItemEntity>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListInbox) -> Result<Page<InboxItemEntity>, Error> {
        let rows = self
            .db
            .process(ListInboxItems {
                subject: input.guard.subject().object.0,
                before: input.page.after.unwrap_or(Uuid::max()),
                limit: input.page.limit(),
            })
            .await?;
        Ok(Page::from_rows(&input.page, rows, |item| item.id))
    }
}

impl Processor<CountUnread> for InboxService {
    type Output = u64;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CountUnread) -> Result<u64, Error> {
        let count = self
            .db
            .process(CountUnreadInboxItems {
                subject: input.guard.subject().object.0,
            })
            .await?;
        // A count is never negative.
        Ok(u64::try_from(count).unwrap_or_default())
    }
}

impl Processor<MarkRead> for InboxService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: MarkRead) -> Result<(), Error> {
        let found = self
            .db
            .process(MarkInboxItemRead {
                id: input.item,
                subject: input.guard.subject().object.0,
            })
            .await?;
        if found { Ok(()) } else { Err(Error::NotFound) }
    }
}

impl Processor<MarkAllRead> for InboxService {
    type Output = u64;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: MarkAllRead) -> Result<u64, Error> {
        Ok(self
            .db
            .process(MarkAllInboxItemsRead {
                subject: input.guard.subject().object.0,
            })
            .await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::kind::{Category, Identity};
    use crate::utils::locale::Locale;

    struct TestNotice {
        name: String,
    }

    impl NotificationKind for TestNotice {
        const KEY: &'static str = "test.notice";
        const CATEGORY: Category = Category::Membership;
        const MANDATORY: bool = false;
        const DEFAULT_CHANNELS: &'static [ChannelKey] = &[INBOX];

        fn identity(&self, identity: &mut Identity) {
            identity.push_str(&self.name);
        }
    }

    crate::inbox_templates!(TestNotice {
        En => ("test_notice/en/inbox_title.txt", "test_notice/en/inbox_body.txt"),
        Ja => ("test_notice/ja/inbox_title.txt", "test_notice/ja/inbox_body.txt"),
    });

    impl InboxKind for TestNotice {}

    fn render(locale: Locale) -> InboxMessage {
        let kind = TestNotice {
            name: "<b>Ann</b>".to_owned(),
        };
        let cx = RenderContext {
            locale,
            site_name: "Airi".to_owned(),
            recipient_name: Some("Ann".to_owned()),
        };
        <TestNotice as Render<InboxChannel>>::render(&kind, &cx).unwrap()
    }

    #[test]
    fn the_title_and_body_are_trimmed_unescaped_text() {
        let message = render(Locale::En);
        assert_eq!(message.title, "Hello <b>Ann</b>");
        assert_eq!(message.body, "Welcome to Airi, <b>Ann</b>.");
    }

    #[test]
    fn each_locale_has_its_own_templates() {
        let message = render(Locale::Ja);
        assert_eq!(message.title, "こんにちは <b>Ann</b>");
    }
}
