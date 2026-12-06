//! SAML signing certificates: the first active certificate under
//! concurrency, a rotation from start to activation, and a cancelled one.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database) and
//! Redis (`REDIS_URL`, default `redis://127.0.0.1:6379`), shared by every
//! test database.

use base::Error;
use base::entities::redis::RedisDb;
use connection::entities::db::saml_certificate::SamlCertificateState;
use connection::permissions::{ReadSigningKeys, WriteSigningKeys};
use connection::services::saml_certificate::{
    ActivateSamlCertificate, CancelSamlCertificateRotation, ListSamlCertificates,
    PublishedSamlCertificates, SamlCertificateService, StartSamlCertificateRotation,
};
use kanau::processor::Processor;
use membership::services::access::{Allowed, Guard};
use membership::services::authz_cache::membership_db;
use membership::services::permission_sync::{PermissionSyncService, SyncPermissions};
use membership::services::resolver::PermissionResolver;
use rebac::{Action, AuthMethod, Caller, Organization, Subject};
use sqlx::PgPool;
use std::time::SystemTime;
use uuid::Uuid;
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};
use wakuwaku::proof::{CheckOrder, prove};

const IDENTITY_ADMIN_ROLE: &str = "00000000-0000-7000-8000-000000000002";

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    certificates: SamlCertificateService,
    admin: Uuid,
}

async fn env(pool: PgPool) -> Env {
    let connection = redis::Client::open(
        std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".into()),
    )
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
            .chain(connection::permissions::PERMISSIONS)
            .copied()
            .collect(),
    })
    .await
    .unwrap();
    Env {
        certificates: SamlCertificateService::new(Db::new(PgSource::new(pool.clone())), redis),
        resolver,
        admin: admin(&pool).await,
        pool,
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
    async fn write(&self) -> Guard<Organization, Allowed<WriteSigningKeys, Organization>> {
        prove::<_, Allowed<WriteSigningKeys, Organization>>(
            Action::new(caller(self.admin), Organization),
            &self.resolver,
            CheckOrder::Sequential,
        )
        .await
        .unwrap()
    }

    async fn read(&self) -> Guard<Organization, Allowed<ReadSigningKeys, Organization>> {
        prove::<_, Allowed<ReadSigningKeys, Organization>>(
            Action::new(caller(self.admin), Organization),
            &self.resolver,
            CheckOrder::Sequential,
        )
        .await
        .unwrap()
    }

    async fn published(&self) -> Vec<Vec<u8>> {
        self.certificates
            .process(PublishedSamlCertificates)
            .await
            .unwrap()
    }

    /// The state and whether a private key is kept, of certificate `id`;
    /// `None` if there is no such row.
    async fn row(&self, id: Uuid) -> Option<(String, bool)> {
        sqlx::query_as(
            r#"SELECT "state", "private_key" IS NOT NULL
               FROM "connection"."saml_certificate" WHERE "id" = $1"#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .unwrap()
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_first_uses_share_one_active_certificate(pool: PgPool) {
    let env = env(pool).await;
    let (a, b) = tokio::join!(
        env.certificates.process(PublishedSamlCertificates),
        env.certificates.process(PublishedSamlCertificates)
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.len(), 1);
    assert_eq!(a, b);
    let (count,): (i64,) = sqlx::query_as(
        r#"SELECT count(*) FROM "connection"."saml_certificate" WHERE "state" = 'active'"#,
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_rotation_publishes_activates_and_retires(pool: PgPool) {
    let env = env(pool).await;
    let listed = env
        .certificates
        .process(ListSamlCertificates {
            guard: env.read().await,
        })
        .await
        .unwrap();
    let [first] = listed.as_slice() else {
        panic!("one certificate at first: {listed:?}");
    };
    assert_eq!(first.state, SamlCertificateState::Active);
    let first = first.clone();

    let pending = env
        .certificates
        .process(StartSamlCertificateRotation {
            guard: env.write().await,
        })
        .await
        .unwrap();
    assert_eq!(pending.state, SamlCertificateState::Pending);
    assert_eq!(
        env.published().await,
        [first.certificate.clone(), pending.certificate.clone()]
    );

    let again = env
        .certificates
        .process(StartSamlCertificateRotation {
            guard: env.write().await,
        })
        .await
        .unwrap();
    assert_eq!(again.id, pending.id);

    let refused = env
        .certificates
        .process(ActivateSamlCertificate {
            guard: env.write().await,
            id: first.id,
        })
        .await;
    assert!(matches!(refused, Err(Error::NotFound)), "{refused:?}");
    assert_eq!(env.row(first.id).await, Some(("active".to_owned(), true)));

    let activated = env
        .certificates
        .process(ActivateSamlCertificate {
            guard: env.write().await,
            id: pending.id,
        })
        .await
        .unwrap();
    assert_eq!(activated.id, pending.id);
    assert_eq!(activated.state, SamlCertificateState::Active);
    assert!(activated.activated_at.is_some());
    assert_eq!(env.row(first.id).await, Some(("retired".to_owned(), false)));
    assert_eq!(env.published().await, [pending.certificate]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_cancelled_rotation_unpublishes_its_certificate(pool: PgPool) {
    let env = env(pool).await;
    let active = env.published().await;
    let pending = env
        .certificates
        .process(StartSamlCertificateRotation {
            guard: env.write().await,
        })
        .await
        .unwrap();
    env.certificates
        .process(CancelSamlCertificateRotation {
            guard: env.write().await,
            id: pending.id,
        })
        .await
        .unwrap();
    assert_eq!(env.published().await, active);
    assert_eq!(env.row(pending.id).await, None);
    let again = env
        .certificates
        .process(CancelSamlCertificateRotation {
            guard: env.write().await,
            id: pending.id,
        })
        .await;
    assert!(matches!(again, Err(Error::NotFound)), "{again:?}");
}
