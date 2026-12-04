//! `Deliver` sends each kind occurrence to each recipient on each channel
//! once, records a recipient without an address as skipped, skips a
//! subject that doesn't exist, and leaves out a channel the recipient turned
//! off unless the kind is mandatory; the inbox stores one item per delivery;
//! the lockout hook delivers a notice exactly for the events that ask for
//! one; and an invitation goes to the address its event names, unverified as
//! it is.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database) and
//! Redis (`REDIS_URL`, default `redis://127.0.0.1:6379`). No sender is
//! configured, so `mailer` stores every message as sent and never publishes:
//! Iggy is not needed.

use askama::Template;
use auth::events::sign_in::IdentifierLocked;
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use kanau::processor::Processor;
use mailer::services::mailer::MailerService;
use membership::events::invitation::InvitationIssued;
use membership::services::query::MembershipQueryService;
use notification::entities::db::delivery::DeliveryId;
use notification::entities::db::inbox_item::InsertInboxItem;
use notification::entities::db::preference::{DeletePreference, UpsertPreference};
use notification::hooks::invitation_issued::NotifyInvitationIssued;
use notification::hooks::sign_in_locked::NotifySignInLocked;
use notification::services::channel::ChannelKey;
use notification::services::deliver::{Deliver, NotificationService};
use notification::services::email::{
    EMAIL, EmailChannel, EmailKind, EmailTemplates, RenderedEmail,
};
use notification::services::inbox::{INBOX, InboxChannel, InboxKind, InboxMessage, InboxTemplates};
use notification::services::kind::{Category, Identity, NotificationKind, RenderContext};
use rebac::Subject;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;
use wakuwaku::ServiceCreation;
use wakuwaku::deps::iggy::prelude::IggyClient;
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::{EventHandler, Publisher};

/// One occurrence per `id`.
struct Ping {
    id: Uuid,
}

impl NotificationKind for Ping {
    const KEY: &'static str = "test.deliver";
    const CATEGORY: Category = Category::Membership;
    const MANDATORY: bool = false;
    const DEFAULT_CHANNELS: &'static [ChannelKey] = &[EMAIL];

    fn identity(&self, identity: &mut Identity) {
        identity.push_uuid(self.id);
    }
}

#[derive(Template)]
#[template(source = "Notice {{ id }}", ext = "txt")]
struct PingSubject {
    id: Uuid,
}

#[derive(Template)]
#[template(source = "<p>Notice {{ id }}</p>", ext = "html")]
struct PingHtml {
    id: Uuid,
}

impl EmailTemplates for Ping {
    fn render_email(&self, _: &RenderContext) -> askama::Result<RenderedEmail> {
        Ok(RenderedEmail {
            subject: PingSubject { id: self.id }.render()?,
            html: PingHtml { id: self.id }.render()?,
        })
    }
}

impl EmailKind for Ping {}

impl InboxTemplates for Ping {
    fn render_inbox(&self, _: &RenderContext) -> askama::Result<InboxMessage> {
        Ok(InboxMessage {
            title: format!("Notice {}", self.id),
            body: "Something happened.".to_owned(),
        })
    }
}

impl InboxKind for Ping {}

/// A mandatory kind, one occurrence per `id`.
struct Alarm {
    id: Uuid,
}

impl NotificationKind for Alarm {
    const KEY: &'static str = "test.alarm";
    const CATEGORY: Category = Category::Security;
    const MANDATORY: bool = true;
    const DEFAULT_CHANNELS: &'static [ChannelKey] = &[EMAIL];

    fn identity(&self, identity: &mut Identity) {
        identity.push_uuid(self.id);
    }
}

impl EmailTemplates for Alarm {
    fn render_email(&self, cx: &RenderContext) -> askama::Result<RenderedEmail> {
        Ping { id: self.id }.render_email(cx)
    }
}

impl EmailKind for Alarm {}

impl InboxTemplates for Alarm {
    fn render_inbox(&self, cx: &RenderContext) -> askama::Result<InboxMessage> {
        Ping { id: self.id }.render_inbox(cx)
    }
}

impl InboxKind for Alarm {}

async fn redis() -> RedisDb<ReadWrite> {
    let connection = redis::Client::open(
        std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".into()),
    )
    .unwrap()
    .get_connection_manager()
    .await
    .unwrap();
    Db::new(RedisSource::new(connection))
}

/// Never connected: nothing publishes without a sender.
fn publisher() -> Publisher {
    let client = IggyClient::from_connection_string("iggy://iggy:iggy@127.0.0.1:8090").unwrap();
    Publisher::new(Arc::new(client), "airi").unwrap()
}

/// The channel set `app-server` delivers on.
async fn service(pool: &PgPool) -> NotificationService<(EmailChannel, InboxChannel)> {
    let db: Db<PgSource, ReadWrite> = Db::new(PgSource::new(pool.clone()));
    let loader = ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis().await);
    let email = EmailChannel::new(MailerService::new(db.clone(), publisher()), loader.clone());
    let inbox = InboxChannel::new(db.clone());
    NotificationService::new(
        db,
        MembershipQueryService::new(Db::new(PgSource::new(pool.clone()))),
        loader,
        (email, inbox),
    )
}

/// An active member with one contact address.
async fn member(pool: &PgPool, username: &str, verified: bool) -> Subject {
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'member')"#)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."member" ("id", "state", "username", "display_name")
           VALUES ($1, 'active', $2, $2)"#,
    )
    .bind(id)
    .bind(username)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."contact_address" ("id", "member_id", "address", "verified")
           VALUES ($1, $2, $3, $4)"#,
    )
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(format!("{username}@example.com"))
    .bind(verified)
    .execute(pool)
    .await
    .unwrap();
    Subject::Member(id)
}

/// `(status, finished, has message)` of each delivery to `subject`.
async fn deliveries(pool: &PgPool, subject: Subject) -> Vec<(String, bool, bool)> {
    sqlx::query_as(
        r#"SELECT "status", "finished_at" IS NOT NULL, "message" IS NOT NULL
           FROM "notification"."delivery" WHERE "subject_id" = $1 ORDER BY "created_at""#,
    )
    .bind(subject.id())
    .fetch_all(pool)
    .await
    .unwrap()
}

/// `(title, format)` of each message stored for `address`.
async fn mail(pool: &PgPool, address: &str) -> Vec<(String, String)> {
    sqlx::query_as(
        r#"SELECT "title", "format" FROM "mailer"."send_box"
           WHERE "send_to_address" = $1 ORDER BY "mail_id""#,
    )
    .bind(address)
    .fetch_all(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_occurrence_reaches_a_recipient_once(pool: PgPool) {
    let service = service(&pool).await;
    let ann = member(&pool, "ann", true).await;
    let id = Uuid::now_v7();

    for _ in 0..2 {
        service
            .process(Deliver {
                kind: Ping { id },
                recipients: vec![ann, ann],
            })
            .await
            .unwrap();
    }
    assert_eq!(
        deliveries(&pool, ann).await,
        [("done".to_owned(), true, true)]
    );
    assert_eq!(
        mail(&pool, "ann@example.com").await,
        [(format!("Notice {id}"), "html".to_owned())]
    );

    // Another occurrence is another notice.
    let next = Uuid::now_v7();
    service
        .process(Deliver {
            kind: Ping { id: next },
            recipients: vec![ann],
        })
        .await
        .unwrap();
    assert_eq!(deliveries(&pool, ann).await.len(), 2);
    assert_eq!(mail(&pool, "ann@example.com").await.len(), 2);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_recipient_without_an_address_is_skipped(pool: PgPool) {
    let service = service(&pool).await;
    let bob = member(&pool, "bob", false).await;

    service
        .process(Deliver {
            kind: Ping { id: Uuid::now_v7() },
            recipients: vec![bob],
        })
        .await
        .unwrap();
    assert_eq!(
        deliveries(&pool, bob).await,
        [("skipped".to_owned(), true, true)]
    );
    assert!(mail(&pool, "bob@example.com").await.is_empty());
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_subject_that_does_not_exist_is_skipped(pool: PgPool) {
    let service = service(&pool).await;
    let ghost = Subject::Member(Uuid::now_v7());

    service
        .process(Deliver {
            kind: Ping { id: Uuid::now_v7() },
            recipients: vec![ghost],
        })
        .await
        .unwrap();
    assert!(deliveries(&pool, ghost).await.is_empty());
}

/// Turn `channel` on or off for `category`, as the preference RPC does.
async fn prefer(
    pool: &PgPool,
    subject: Subject,
    category: Category,
    channel: ChannelKey,
    enabled: bool,
) {
    let db: Db<PgSource, ReadWrite> = Db::new(PgSource::new(pool.clone()));
    db.process(UpsertPreference {
        subject,
        category: category.as_str(),
        channel: channel.0,
        enabled,
    })
    .await
    .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_channel_turned_off_gets_nothing_until_turned_back(pool: PgPool) {
    let service = service(&pool).await;
    let ann = member(&pool, "ann", true).await;
    // The last choice wins.
    prefer(&pool, ann, Category::Membership, EMAIL, true).await;
    prefer(&pool, ann, Category::Membership, EMAIL, false).await;
    // Another category's choice changes nothing here.
    prefer(&pool, ann, Category::Security, EMAIL, true).await;

    service
        .process(Deliver {
            kind: Ping { id: Uuid::now_v7() },
            recipients: vec![ann],
        })
        .await
        .unwrap();
    assert!(deliveries(&pool, ann).await.is_empty());
    assert!(mail(&pool, "ann@example.com").await.is_empty());

    // Cleared: the kind's default channels apply again.
    let db: Db<PgSource, ReadWrite> = Db::new(PgSource::new(pool.clone()));
    let cleared = db
        .process(DeletePreference {
            subject: ann,
            category: Category::Membership.as_str(),
            channel: EMAIL.0,
        })
        .await
        .unwrap();
    assert!(cleared);
    service
        .process(Deliver {
            kind: Ping { id: Uuid::now_v7() },
            recipients: vec![ann],
        })
        .await
        .unwrap();
    assert_eq!(
        deliveries(&pool, ann).await,
        [("done".to_owned(), true, true)]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_mandatory_kind_ignores_a_channel_turned_off(pool: PgPool) {
    let service = service(&pool).await;
    let ann = member(&pool, "ann", true).await;
    prefer(&pool, ann, Category::Security, EMAIL, false).await;

    service
        .process(Deliver {
            kind: Alarm { id: Uuid::now_v7() },
            recipients: vec![ann],
        })
        .await
        .unwrap();
    assert_eq!(
        deliveries(&pool, ann).await,
        [("done".to_owned(), true, true)]
    );
    assert_eq!(mail(&pool, "ann@example.com").await.len(), 1);
}

/// `(kind, title, body)` of each inbox item of `subject`, oldest first.
async fn inbox(pool: &PgPool, subject: Subject) -> Vec<(String, String, String)> {
    sqlx::query_as(
        r#"SELECT "kind", "title", "body" FROM "notification"."inbox_item"
           WHERE "subject_id" = $1 ORDER BY "id""#,
    )
    .bind(subject.id())
    .fetch_all(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_inbox_stores_one_item_per_delivery(pool: PgPool) {
    let service = service(&pool).await;
    let ann = member(&pool, "ann", true).await;
    // `Ping` defaults to email only; Ann adds the inbox.
    prefer(&pool, ann, Category::Membership, INBOX, true).await;
    let id = Uuid::now_v7();

    service
        .process(Deliver {
            kind: Ping { id },
            recipients: vec![ann],
        })
        .await
        .unwrap();
    let item = (
        "test.deliver".to_owned(),
        format!("Notice {id}"),
        "Something happened.".to_owned(),
    );
    assert_eq!(inbox(&pool, ann).await, std::slice::from_ref(&item));
    assert_eq!(mail(&pool, "ann@example.com").await.len(), 1);

    // The channel ran again for the same delivery, as after a crash before
    // the delivery was marked done: nothing more is stored.
    let delivery: Uuid = sqlx::query_scalar(
        r#"SELECT "id" FROM "notification"."delivery" WHERE "subject_id" = $1 AND "channel" = 'inbox'"#,
    )
    .bind(ann.id())
    .fetch_one(&pool)
    .await
    .unwrap();
    let db: Db<PgSource, ReadWrite> = Db::new(PgSource::new(pool.clone()));
    let stored = db
        .process(InsertInboxItem {
            id: Uuid::now_v7(),
            delivery_id: DeliveryId(delivery),
            subject: ann,
            kind: "test.deliver",
            title: "Again".to_owned(),
            body: "Again".to_owned(),
        })
        .await
        .unwrap();
    assert!(!stored);
    assert_eq!(inbox(&pool, ann).await, [item]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_lockout_is_told_to_its_member_only_when_the_event_asks(pool: PgPool) {
    let hook = NotifySignInLocked::create_service(service(&pool).await);
    let ann = member(&pool, "ann", true).await;
    let locked = |locked_at_unix_ms: i64, notify_member: bool| IdentifierLocked {
        member_id: ann.id(),
        locked_at_unix_ms,
        locked_until_unix_ms: locked_at_unix_ms + 900_000,
        ip: "203.0.113.7".to_owned(),
        notify_member,
    };

    // `auth` throttled this one, or `notify_member` is off.
    hook.handle(&[locked(1_796_292_000_000, false)])
        .await
        .unwrap();
    assert!(deliveries(&pool, ann).await.is_empty());

    // Delivered once, however often the event arrives.
    for _ in 0..2 {
        hook.handle(&[locked(1_796_292_900_000, true)])
            .await
            .unwrap();
    }
    let channels: Vec<(String, String, String)> = sqlx::query_as(
        r#"SELECT "kind", "channel", "status" FROM "notification"."delivery"
           WHERE "subject_id" = $1 ORDER BY "channel""#,
    )
    .bind(ann.id())
    .fetch_all(&pool)
    .await
    .unwrap();
    let done = |channel: &str| {
        (
            "auth.sign_in_locked".to_owned(),
            channel.to_owned(),
            "done".to_owned(),
        )
    };
    assert_eq!(channels, [done("email"), done("inbox")]);
    assert_eq!(mail(&pool, "ann@example.com").await.len(), 1);
    assert_eq!(inbox(&pool, ann).await.len(), 1);
}

/// An invited member, without names, with one unverified address.
async fn invited(pool: &PgPool, address: &str) -> Subject {
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'member')"#)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(r#"INSERT INTO "membership"."member" ("id", "state") VALUES ($1, 'invited')"#)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."contact_address" ("id", "member_id", "address", "verified")
           VALUES ($1, $2, $3, false)"#,
    )
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(address)
    .execute(pool)
    .await
    .unwrap();
    Subject::Member(id)
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_invitation_goes_to_its_unverified_address_once(pool: PgPool) {
    let hook = NotifyInvitationIssued::create_service(service(&pool).await);
    let invitee = invited(&pool, "ann@example.com").await;
    let issued = InvitationIssued {
        invitation_id: Uuid::now_v7(),
        member_id: invitee.id(),
        address: "ann@example.com".to_owned(),
        link: "http://localhost:5173/invitations/inv_x".to_owned(),
        inviter_name: Some("Bob".to_owned()),
        expires_at_ms: 1_796_292_900_000,
    };

    for _ in 0..2 {
        hook.handle(std::slice::from_ref(&issued)).await.unwrap();
    }
    assert_eq!(
        deliveries(&pool, invitee).await,
        [("done".to_owned(), true, true)]
    );
    assert_eq!(
        mail(&pool, "ann@example.com").await,
        [("You're invited to Airi".to_owned(), "html".to_owned())]
    );
}
