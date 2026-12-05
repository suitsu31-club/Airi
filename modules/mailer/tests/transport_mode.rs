//! Switching the transport mode keeps every other `@mailer/transport`
//! setting.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database) and
//! Redis (`REDIS_URL`, default `redis://127.0.0.1:6379`, without a database
//! number). The config cache goes to Redis database 11, so the stored config
//! doesn't reach the tests that expect the defaults.

use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, ConfigUpdater, LoadConfig, UpdateConfig};
use kanau::processor::Processor;
use mailer::config::{MailerConfig, MailerMode};
use mailer::services::manage::{GetTransport, MailerManageService, SetTransportMode};
use sqlx::PgPool;
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};

#[sqlx::test(migrations = "../../migrations")]
async fn switching_the_mode_keeps_the_other_settings(pool: PgPool) {
    let url = std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".into());
    let connection = redis::Client::open(format!("{}/11", url.trim_end_matches('/')))
        .unwrap()
        .get_connection_manager()
        .await
        .unwrap();
    let redis: RedisDb<ReadWrite> = Db::new(RedisSource::new(connection));
    let loader = ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    let updater = ConfigUpdater::new(Db::new(PgSource::new(pool.clone())), redis);
    let stored = MailerConfig {
        mode: MailerMode::Mocked,
        stale_after_secs: 120,
        delete_mail_older_than: 3600,
    };
    updater
        .process(UpdateConfig {
            value: stored,
            by: None,
        })
        .await
        .unwrap();
    let manage =
        MailerManageService::new(Db::new(PgSource::new(pool)), None, loader.clone(), updater);

    let view = manage
        .process(SetTransportMode {
            mode: MailerMode::Smtp,
            by: None,
        })
        .await
        .unwrap();
    assert_eq!(view.mode, MailerMode::Smtp);
    assert!(!view.secret_key_set);
    assert_eq!(
        loader
            .process(LoadConfig::<MailerConfig>::new())
            .await
            .unwrap(),
        MailerConfig {
            mode: MailerMode::Smtp,
            ..stored
        }
    );
    assert_eq!(
        manage.process(GetTransport).await.unwrap().mode,
        MailerMode::Smtp
    );
}
