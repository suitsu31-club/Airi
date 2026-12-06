//! Outbound webhooks end to end: queueing an event for the endpoints
//! subscribed to it, signed delivery, retries until the endpoint is
//! disabled, the dispatcher's claim, and test deliveries.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the `connection_webhook` topic provisioned). Every
//! test sets `@connection/webhook` `allow_private_targets`, in the config
//! cache every test database shares, to reach its receiver on loopback.

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, ConfigUpdater, UpdateConfig};
use connection::config::WebhookConfig;
use connection::entities::db::webhook_delivery::{
    ClaimDueWebhookDeliveries, DeliveryStatus, EnqueueWebhookDeliveries, WebhookDeliveryEntity,
};
use connection::entities::db::webhook_endpoint::WebhookEndpointId;
use connection::permissions::{ReadWebhooks, WriteWebhooks};
use connection::services::webhook::client::WebhookClient;
use connection::services::webhook::payload::WebhookPayload;
use connection::services::webhook::{
    CreateWebhookEndpoint, CreatedEndpoint, DispatchDueWebhooks, EndpointView, EnqueueWebhookEvent,
    GetWebhookEndpoint, ListWebhookDeliveries, ReadWebhooksGuard, SendTestWebhook,
    UpdateWebhookEndpoint, WebhookService, WriteWebhooksGuard,
};
use connection::utils::time::utc;
use connection::utils::webhook::{secret_key, signature};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::events::member::MemberCreated;
use membership::services::access::Allowed;
use membership::services::authz_cache::membership_db;
use membership::services::page::PageRequest;
use membership::services::permission_sync::{PermissionSyncService, SyncPermissions};
use membership::services::resolver::PermissionResolver;
use rebac::{Action, AuthMethod, Caller, Organization, Subject};
use serde_json::Value;
use sqlx::PgPool;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use time::PrimitiveDateTime;
use type_safe_data::encryption::Key256;
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::{CheckOrder, prove};

const IDENTITY_ADMIN_ROLE: &str = "00000000-0000-7000-8000-000000000002";

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    webhooks: WebhookService,
    /// An identity admin: may manage the webhook endpoints.
    admin: MemberId,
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
    let iggy = IggyClient::from_connection_string(
        &std::env::var("IGGY_URL").unwrap_or_else(|_| "iggy://iggy:iggy@127.0.0.1:8090".into()),
    )
    .unwrap();
    iggy.connect().await.unwrap();
    let publisher = Publisher::new(
        Arc::new(iggy),
        &std::env::var("IGGY_STREAM").unwrap_or_else(|_| "airi".into()),
    )
    .unwrap();
    let resolver = PermissionResolver::new(
        Db::<PgSource, ReadOnly>::new(PgSource::new(pool.clone())),
        redis.clone(),
    );
    let db = membership_db(Db::new(PgSource::new(pool.clone())), redis.clone());
    PermissionSyncService::new(db)
        .process(SyncPermissions {
            specs: membership::permissions::PERMISSIONS
                .iter()
                .chain(connection::permissions::PERMISSIONS)
                .copied()
                .collect(),
        })
        .await
        .unwrap();
    ConfigUpdater::new(Db::new(PgSource::new(pool.clone())), redis.clone())
        .process(UpdateConfig {
            value: WebhookConfig {
                allow_private_targets: true,
                ..WebhookConfig::default()
            },
            by: None,
        })
        .await
        .unwrap();
    let admin = member(&pool, "admin").await;
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
           SELECT $1, "id", "kind", $3, 'member' FROM "membership"."role" WHERE "id" = $2::uuid"#,
    )
    .bind(Uuid::now_v7())
    .bind(IDENTITY_ADMIN_ROLE)
    .bind(admin.0)
    .execute(&pool)
    .await
    .unwrap();
    Env {
        webhooks: WebhookService::new(
            Db::new(PgSource::new(pool.clone())),
            publisher,
            ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis),
            WebhookClient::new().unwrap(),
            Some(Arc::new(Key256::from([7; 32]))),
        ),
        resolver,
        pool,
        admin,
    }
}

/// An active member named `username`.
async fn member(pool: &PgPool, username: &str) -> MemberId {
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
    MemberId(id)
}

#[allow(clippy::disallowed_methods)]
fn caller(member: MemberId) -> Caller {
    Caller::new(
        Subject::Member(member.0),
        Uuid::now_v7(),
        SystemTime::now(),
        vec![AuthMethod::Passkey],
    )
}

async fn read_guard(env: &Env) -> ReadWebhooksGuard {
    prove::<_, Allowed<ReadWebhooks, Organization>>(
        Action::new(caller(env.admin), Organization),
        &env.resolver,
        CheckOrder::Sequential,
    )
    .await
    .unwrap()
}

async fn write_guard(env: &Env) -> WriteWebhooksGuard {
    prove::<_, Allowed<WriteWebhooks, Organization>>(
        Action::new(caller(env.admin), Organization),
        &env.resolver,
        CheckOrder::Sequential,
    )
    .await
    .unwrap()
}

fn now() -> PrimitiveDateTime {
    utc(SystemTime::now()).unwrap()
}

/// A webhook receiver: records each request and answers with the status
/// set.
#[derive(Clone)]
struct Receiver {
    url: String,
    status: Arc<AtomicU16>,
    requests: Arc<Mutex<Vec<(HeaderMap, String)>>>,
}

impl Receiver {
    async fn start(status: u16) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let receiver = Self {
            url: format!("http://127.0.0.1:{port}/hook"),
            status: Arc::new(AtomicU16::new(status)),
            requests: Arc::new(Mutex::new(Vec::new())),
        };
        let app = Router::new()
            .route("/hook", post(receive))
            .with_state(receiver.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        receiver
    }

    fn requests(&self) -> Vec<(HeaderMap, String)> {
        self.requests.lock().unwrap().clone()
    }
}

async fn receive(State(receiver): State<Receiver>, headers: HeaderMap, body: String) -> StatusCode {
    receiver.requests.lock().unwrap().push((headers, body));
    StatusCode::from_u16(receiver.status.load(Ordering::SeqCst)).unwrap()
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers.get(name).unwrap().to_str().unwrap()
}

async fn create(env: &Env, url: &str, types: &[&str]) -> CreatedEndpoint {
    env.webhooks
        .process(CreateWebhookEndpoint {
            guard: write_guard(env).await,
            url: url.to_owned(),
            event_types: types.iter().map(|name| (*name).to_owned()).collect(),
        })
        .await
        .unwrap()
}

async fn enqueue_member_created(env: &Env) -> u64 {
    let event = MemberCreated {
        member_id: Uuid::now_v7(),
        invited: false,
    };
    env.webhooks
        .process(EnqueueWebhookEvent {
            event_type: MemberCreated::TYPE,
            data: event.data(),
        })
        .await
        .unwrap()
}

async fn dispatch(env: &Env, now: PrimitiveDateTime) -> u64 {
    env.webhooks
        .process(DispatchDueWebhooks { now })
        .await
        .unwrap()
}

async fn deliveries(env: &Env, endpoint: WebhookEndpointId) -> Vec<WebhookDeliveryEntity> {
    env.webhooks
        .process(ListWebhookDeliveries {
            guard: read_guard(env).await,
            endpoint_id: endpoint,
            page: PageRequest::default(),
        })
        .await
        .unwrap()
        .items
}

async fn endpoint(env: &Env, id: WebhookEndpointId) -> EndpointView {
    env.webhooks
        .process(GetWebhookEndpoint {
            guard: read_guard(env).await,
            id,
        })
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_event_is_delivered_signed_to_the_endpoints_subscribed_to_it(pool: PgPool) {
    let env = env(pool).await;
    let receiver = Receiver::start(200).await;
    let a = create(&env, &receiver.url, &["member.created"]).await;
    let b = create(&env, &receiver.url, &["grant.added"]).await;

    assert_eq!(enqueue_member_created(&env).await, 1);
    assert_eq!(dispatch(&env, now()).await, 1);

    let requests = receiver.requests();
    assert_eq!(requests.len(), 1);
    let (headers, body) = &requests[0];
    let msg_id = header(headers, "webhook-id");
    let timestamp: i64 = header(headers, "webhook-timestamp").parse().unwrap();
    let key = secret_key(&a.secret).unwrap();
    assert_eq!(
        header(headers, "webhook-signature"),
        signature(&key, msg_id, timestamp, body)
    );
    assert_eq!(header(headers, "content-type"), "application/json");
    let payload: Value = serde_json::from_str(body).unwrap();
    assert_eq!(payload["id"], msg_id);
    assert_eq!(payload["type"], "member.created");

    let logged = deliveries(&env, a.endpoint.id).await;
    assert_eq!(logged.len(), 1);
    assert_eq!(logged[0].status, DeliveryStatus::Delivered);
    assert_eq!(logged[0].response_status, Some(200));
    assert_eq!(logged[0].attempts, 1);
    assert_eq!(logged[0].event_id.to_string(), msg_id);
    assert!(deliveries(&env, b.endpoint.id).await.is_empty());
    // Nothing is left to send.
    assert_eq!(dispatch(&env, now()).await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_delivery_that_keeps_failing_disables_its_endpoint(pool: PgPool) {
    let env = env(pool).await;
    let receiver = Receiver::start(500).await;
    let created = create(&env, &receiver.url, &["member.created"]).await;
    let id = created.endpoint.id;

    assert_eq!(enqueue_member_created(&env).await, 1);
    let start = now();
    // The longest wait, 24 h plus 10 % jitter, is under 30 h.
    for attempt in 0..10 {
        let at = start + time::Duration::hours(30 * attempt);
        assert_eq!(dispatch(&env, at).await, 1, "attempt {attempt}");
        let logged = deliveries(&env, id).await;
        let expected = if attempt < 9 {
            DeliveryStatus::Pending
        } else {
            DeliveryStatus::Failed
        };
        assert_eq!(logged[0].status, expected, "attempt {attempt}");
    }
    let logged = deliveries(&env, id).await;
    assert_eq!(logged[0].attempts, 10);
    assert_eq!(logged[0].response_status, Some(500));
    assert_eq!(
        logged[0].error.as_deref(),
        Some("the endpoint answered 500 Internal Server Error")
    );
    // Every retry kept the delivery's ID.
    let requests = receiver.requests();
    assert_eq!(requests.len(), 10);
    assert!(
        requests
            .iter()
            .all(|(headers, _)| header(headers, "webhook-id") == logged[0].event_id.to_string())
    );

    let disabled = endpoint(&env, id).await;
    assert!(!disabled.enabled);
    assert!(disabled.disabled_at.is_some());
    assert_eq!(enqueue_member_created(&env).await, 0);

    let enabled = env
        .webhooks
        .process(UpdateWebhookEndpoint {
            guard: write_guard(&env).await,
            id,
            url: receiver.url.clone(),
            event_types: vec!["member.created".to_owned()],
            enabled: true,
        })
        .await
        .unwrap();
    assert!(enabled.enabled);
    assert_eq!(enabled.disabled_at, None);
    assert_eq!(enqueue_member_created(&env).await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_claimed_delivery_is_not_claimed_again_before_its_lease_ends(pool: PgPool) {
    let env = env(pool).await;
    let enabled = create(&env, "https://hooks.example.com/a", &["member.created"]).await;
    let disabled = create(&env, "https://hooks.example.com/b", &["member.created"]).await;
    let db: Db<PgSource, ReadWrite> = Db::new(PgSource::new(env.pool.clone()));
    let now = now();
    for _ in 0..2 {
        let queued = db
            .process(EnqueueWebhookDeliveries {
                event_id: Uuid::now_v7(),
                event_type: MemberCreated::TYPE,
                payload: "{}".to_owned(),
                now,
            })
            .await
            .unwrap();
        assert_eq!(queued, 2);
    }
    // Disabled with its deliveries still pending, as if it failed elsewhere.
    sqlx::query(r#"UPDATE "connection"."webhook_endpoint" SET "enabled" = false WHERE "id" = $1"#)
        .bind(disabled.endpoint.id.0)
        .execute(&env.pool)
        .await
        .unwrap();

    let lease_until = now + time::Duration::seconds(60);
    let claim = |at: PrimitiveDateTime| {
        let db = db.clone();
        async move {
            db.process(ClaimDueWebhookDeliveries {
                now: at,
                lease_until: at + time::Duration::seconds(60),
                limit: 50,
            })
            .await
            .unwrap()
        }
    };
    let first = claim(now).await;
    assert_eq!(first.len(), 2);
    assert!(
        first
            .iter()
            .all(|delivery| delivery.endpoint_id == enabled.endpoint.id)
    );
    assert!(claim(now).await.is_empty());
    // Once the lease ends, a delivery whose attempt was never recorded is
    // due again.
    assert_eq!(claim(lease_until).await.len(), 2);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_test_delivery_is_sent_once_and_never_changes_the_endpoint(pool: PgPool) {
    let env = env(pool).await;
    let receiver = Receiver::start(200).await;
    let created = create(&env, &receiver.url, &["grant.added"]).await;
    let id = created.endpoint.id;
    let send = async || {
        env.webhooks
            .process(SendTestWebhook {
                guard: write_guard(&env).await,
                id,
            })
            .await
            .unwrap()
    };

    let delivered = send().await;
    assert_eq!(delivered.status, DeliveryStatus::Delivered);
    assert_eq!(delivered.event_type, "webhook.test");
    assert_eq!(delivered.attempts, 1);
    assert_eq!(delivered.next_attempt_at, None);
    let requests = receiver.requests();
    assert_eq!(requests.len(), 1);
    let payload: Value = serde_json::from_str(&requests[0].1).unwrap();
    assert_eq!(payload["type"], "webhook.test");
    assert_eq!(payload["data"]["endpoint_id"], id.0.to_string());

    receiver.status.store(500, Ordering::SeqCst);
    let failed = send().await;
    assert_eq!(failed.status, DeliveryStatus::Failed);
    assert_eq!(failed.response_status, Some(500));
    assert!(endpoint(&env, id).await.enabled);
    // Test deliveries are never retried.
    assert_eq!(dispatch(&env, now() + time::Duration::days(30)).await, 0);
    assert_eq!(receiver.requests().len(), 2);
}
