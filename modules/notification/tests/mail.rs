//! Mail administration keeps the notice sender usable: it can't be set to an
//! unknown or disabled sender, and the sender it names can't be renamed or
//! disabled.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database) and
//! Redis (`REDIS_URL`, default `redis://127.0.0.1:6379`, without a database
//! number). The config cache goes to Redis database 12, so the stored notice
//! sender doesn't reach the tests that expect none. Nothing is published:
//! Iggy is not needed.

use base::Error;
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, ConfigUpdater};
use kanau::processor::Processor;
use mailer::services::delivery::MailDeliveryService;
use mailer::services::mailer::MailerService;
use mailer::services::manage::{
    CreateSender, MailerManageService, MailerMode, SenderSettings, SmtpSenderId, SmtpTlsMode,
    VALID_SENDER_SETTINGS,
};
use membership::services::access::Allowed;
use membership::services::authz_cache::membership_db;
use membership::services::permission_sync::{PermissionSyncService, SyncPermissions};
use membership::services::resolver::PermissionResolver;
use notification::permissions::WriteMail;
use notification::services::mail::{
    ListMailSenders, MailAdminService, SetMailSenderEnabled, UpdateMailSender, UpdateMailSettings,
    WriteMailGuard,
};
use rebac::{Action, AuthMethod, Caller, Organization, Subject};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::SystemTime;
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::IggyClient;
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::{CheckOrder, prove};

const IDENTITY_ADMIN_ROLE: &str = "00000000-0000-7000-8000-000000000002";

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    manage: MailerManageService,
    mail: MailAdminService,
}

async fn env(pool: PgPool) -> Env {
    let url = std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".into());
    let connection = redis::Client::open(format!("{}/12", url.trim_end_matches('/')))
        .unwrap()
        .get_connection_manager()
        .await
        .unwrap();
    let redis: RedisDb<ReadWrite> = Db::new(RedisSource::new(connection));
    let resolver = PermissionResolver::new(
        Db::<PgSource, ReadOnly>::new(PgSource::new(pool.clone())),
        redis.clone(),
    );
    PermissionSyncService::new(membership_db(
        Db::new(PgSource::new(pool.clone())),
        redis.clone(),
    ))
    .process(SyncPermissions {
        specs: membership::permissions::PERMISSIONS
            .iter()
            .chain(notification::permissions::PERMISSIONS)
            .copied()
            .collect(),
    })
    .await
    .unwrap();
    let db: Db<PgSource, ReadWrite> = Db::new(PgSource::new(pool.clone()));
    let loader = ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    let updater = ConfigUpdater::new(db.clone(), redis);
    let client = IggyClient::from_connection_string("iggy://iggy:iggy@127.0.0.1:8090").unwrap();
    let publisher = Publisher::new(Arc::new(client), "airi").unwrap();
    let manage = MailerManageService::new(db.clone(), None, loader.clone(), updater.clone());
    let mail = MailAdminService::new(
        manage.clone(),
        MailerService::new(db.clone(), publisher.clone()),
        MailDeliveryService::new(db, publisher, loader.clone(), None),
        loader,
        updater,
    );
    Env {
        pool,
        resolver,
        manage,
        mail,
    }
}

/// An active member holding the identity admin role.
async fn admin(pool: &PgPool) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO "membership"."subject" ("id", "kind") VALUES ($1, 'member')"#)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."member" ("id", "state", "username", "display_name")
           VALUES ($1, 'active', 'admin', 'admin')"#,
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
           SELECT $1, "id", "kind", $3, 'member' FROM "membership"."role" WHERE "id" = $2::uuid"#,
    )
    .bind(Uuid::now_v7())
    .bind(IDENTITY_ADMIN_ROLE)
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    id
}

#[allow(clippy::disallowed_methods)]
fn caller(member: Uuid) -> Caller {
    Caller::new(
        Subject::Member(member),
        Uuid::now_v7(),
        SystemTime::now(),
        vec![AuthMethod::Passkey],
    )
}

impl Env {
    async fn write(&self, admin: Uuid) -> WriteMailGuard {
        prove::<_, Allowed<WriteMail, Organization>>(
            Action::new(caller(admin), Organization),
            &self.resolver,
            CheckOrder::Sequential,
        )
        .await
        .unwrap()
    }

    async fn sender(&self, name: &str, enabled: bool) -> SmtpSenderId {
        self.manage
            .process(CreateSender {
                settings: VALID_SENDER_SETTINGS.prove(settings(name)).unwrap(),
                login: None,
                enabled,
            })
            .await
            .unwrap()
            .id
    }
}

fn settings(name: &str) -> SenderSettings {
    SenderSettings {
        name: name.to_owned(),
        address: "noreply@example.com".parse().unwrap(),
        host: "relay.example.com".to_owned(),
        port: 587,
        tls_mode: SmtpTlsMode::StartTls,
        remark: String::new(),
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_notice_sender_must_be_known_and_enabled(pool: PgPool) {
    let env = env(pool).await;
    let admin = admin(&env.pool).await;
    env.sender("off", false).await;

    for name in ["nobody", "off"] {
        let result = env
            .mail
            .process(UpdateMailSettings {
                guard: env.write(admin).await,
                mode: MailerMode::Smtp,
                notice_sender: Some(name.to_owned()),
            })
            .await;
        assert!(
            matches!(result, Err(Error::InvalidInput)),
            "{name}: {result:?}"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_notice_sender_cannot_be_renamed_or_disabled(pool: PgPool) {
    let env = env(pool).await;
    let admin = admin(&env.pool).await;
    let noreply = env.sender("noreply", true).await;
    let other = env.sender("other", true).await;

    let settings_view = env
        .mail
        .process(UpdateMailSettings {
            guard: env.write(admin).await,
            mode: MailerMode::Mocked,
            notice_sender: Some("noreply".to_owned()),
        })
        .await
        .unwrap();
    assert_eq!(settings_view.notice_sender.as_deref(), Some("noreply"));
    let notices: Vec<(String, bool)> = env
        .mail
        .process(ListMailSenders {
            guard: prove::<_, Allowed<notification::permissions::ReadMail, Organization>>(
                Action::new(caller(admin), Organization),
                &env.resolver,
                CheckOrder::Sequential,
            )
            .await
            .unwrap(),
        })
        .await
        .unwrap()
        .into_iter()
        .map(|view| (view.sender.name, view.sends_notices))
        .collect();
    assert_eq!(
        notices,
        [("noreply".to_owned(), true), ("other".to_owned(), false)]
    );

    let renamed = env
        .mail
        .process(UpdateMailSender {
            guard: env.write(admin).await,
            id: noreply,
            settings: VALID_SENDER_SETTINGS.prove(settings("renamed")).unwrap(),
        })
        .await;
    assert!(matches!(renamed, Err(Error::InvalidInput)), "{renamed:?}");
    let disabled = env
        .mail
        .process(SetMailSenderEnabled {
            guard: env.write(admin).await,
            id: noreply,
            enabled: false,
        })
        .await;
    assert!(matches!(disabled, Err(Error::InvalidInput)), "{disabled:?}");

    // Keeping the name, and any other sender, are fine.
    let kept = env
        .mail
        .process(UpdateMailSender {
            guard: env.write(admin).await,
            id: noreply,
            settings: VALID_SENDER_SETTINGS.prove(settings("noreply")).unwrap(),
        })
        .await
        .unwrap();
    assert!(kept.sends_notices);
    let other = env
        .mail
        .process(SetMailSenderEnabled {
            guard: env.write(admin).await,
            id: other,
            enabled: false,
        })
        .await
        .unwrap();
    assert!(!other.sender.enabled);
}
