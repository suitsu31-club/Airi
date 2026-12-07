//! The application registry: creation with an access rule that admits only
//! its creator, client secret rotation, deletion with the rule, the hosts
//! of proxy applications, and SAML service providers.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the `connection_application` topic provisioned).

use base::Error;
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use connection::entities::db::application::ApplicationId;
use connection::entities::db::oidc_client::{ClientType, ConsentPolicy};
use connection::entities::db::saml_attribute::{AttributeNameFormat, ClaimSource};
use connection::entities::db::saml_service_provider::{NameIdFormat, SloBinding};
use connection::permissions::WriteApplications;
use connection::services::application::{
    ApplicationService, CreateApplication, CreatedApplication, DeleteApplication, GetApplication,
    ProtocolView, UpdateApplication, WriteApplicationsGuard,
};
use connection::services::application_resource;
use connection::services::client_secret::{
    ClientSecretService, IssuedClientSecret, RotateClientSecret, VerifyClientSecret,
};
use connection::services::portal::{ListLaunchableApplications, PortalService};
use connection::services::spec::{
    ApplicationSpec, OidcClientSpec, ProtocolSpec, ProxySpec, SamlAttributeSpec, SamlSpec,
};
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::permissions::WriteAccessRules;
use membership::services::access::{Allowed, MemberObject, OwnerOr, ResourceObject};
use membership::services::access_rule::{
    AccessDecision, AccessRuleService, AllowReason, CheckAccess, DenyReason, ResourceAccessService,
    SetAccessRule,
};
use membership::services::authz_cache::membership_db;
use membership::services::permission_sync::{PermissionSyncService, SyncPermissions};
use membership::services::resolver::PermissionResolver;
use rebac::{Action, AuthMethod, Caller, IsSelf, Organization, Subject};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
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
    access: ResourceAccessService,
    applications: ApplicationService,
    secrets: ClientSecretService,
    rules: AccessRuleService,
    portal: PortalService,
    /// An identity admin: may manage every application.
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
    PermissionSyncService::new(db.clone())
        .process(SyncPermissions {
            specs: membership::permissions::PERMISSIONS
                .iter()
                .chain(connection::permissions::PERMISSIONS)
                .copied()
                .collect(),
        })
        .await
        .unwrap();
    let access = ResourceAccessService::new(db.clone(), resolver.clone());
    let rules = AccessRuleService::new(db);
    let config = ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis);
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
        applications: ApplicationService::new(
            Db::new(PgSource::new(pool.clone())),
            publisher.clone(),
            config,
            access.clone(),
        ),
        portal: PortalService::new(
            Db::new(PgSource::new(pool.clone())),
            access.clone(),
            publisher.clone(),
        ),
        secrets: ClientSecretService::new(Db::new(PgSource::new(pool.clone())), publisher),
        rules,
        access,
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

async fn write_guard(env: &Env) -> WriteApplicationsGuard {
    prove::<_, Allowed<WriteApplications, Organization>>(
        Action::new(caller(env.admin), Organization),
        &env.resolver,
        CheckOrder::Sequential,
    )
    .await
    .unwrap()
}

fn spec() -> ApplicationSpec {
    ApplicationSpec {
        name: "Wiki".to_owned(),
        icon_url: None,
        launch_url: Some("https://wiki.example/".to_owned()),
        protocol: ProtocolSpec::Oidc(OidcClientSpec {
            redirect_uris: vec!["https://wiki.example/cb".to_owned()],
            post_logout_redirect_uris: Vec::new(),
            allowed_scopes: vec!["openid".to_owned(), "profile".to_owned()],
            access_token_lifetime_secs: None,
            id_token_lifetime_secs: None,
            refresh_token_lifetime_secs: None,
            consent_policy: ConsentPolicy::Explicit,
            groups_claim: None,
            roles_claim: None,
            group_filter: vec![],
            profile_in_id_token: false,
            backchannel_logout_uri: None,
            require_pkce: None,
        }),
    }
}

fn proxy_spec(hosts: &[&str]) -> ApplicationSpec {
    ApplicationSpec {
        name: "Grafana".to_owned(),
        icon_url: None,
        launch_url: None,
        protocol: ProtocolSpec::Proxy(ProxySpec {
            hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
        }),
    }
}

async fn create(env: &Env, client_type: ClientType) -> CreatedApplication {
    env.applications
        .process(CreateApplication {
            guard: write_guard(env).await,
            client_type: Some(client_type),
            spec: spec(),
        })
        .await
        .unwrap()
}

async fn create_proxy(env: &Env, hosts: &[&str]) -> Result<CreatedApplication, Error> {
    env.applications
        .process(CreateApplication {
            guard: write_guard(env).await,
            client_type: None,
            spec: proxy_spec(hosts),
        })
        .await
}

/// The hosts of a proxy application's view.
fn hosts(view: &ProtocolView) -> &[String] {
    match view {
        ProtocolView::Proxy { hosts } => hosts,
        _ => panic!("not a proxy application"),
    }
}

async fn check(env: &Env, member: MemberId, id: ApplicationId) -> AccessDecision {
    env.access
        .process(CheckAccess {
            member,
            resource: application_resource(id),
        })
        .await
        .unwrap()
}

async fn rotate(env: &Env, id: ApplicationId) -> Result<IssuedClientSecret, Error> {
    env.secrets
        .process(RotateClientSecret {
            guard: write_guard(env).await,
            application: id,
            overlap: Duration::from_secs(3600),
        })
        .await
}

async fn verifies(env: &Env, id: ApplicationId, value: &str) -> bool {
    env.secrets
        .process(VerifyClientSecret {
            application: id,
            value: value.to_owned(),
        })
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_new_application_admits_only_its_creator(pool: PgPool) {
    let env = env(pool).await;
    let created = create(&env, ClientType::Confidential).await;
    let id = created.application.application.id;
    let secret = created.client_secret.unwrap();
    assert!(secret.starts_with("cs_"));
    let ProtocolView::Oidc { secrets, .. } = &created.application.settings else {
        panic!("not an OIDC application");
    };
    assert_eq!(secrets.len(), 1);
    assert!(verifies(&env, id, &secret).await);

    let other = member(&env.pool, "other").await;
    assert_eq!(
        check(&env, other, id).await,
        AccessDecision::Deny(DenyReason::NotAdmitted)
    );
    assert_eq!(
        check(&env, env.admin, id).await,
        AccessDecision::Allow(AllowReason::Owner)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn rotation_keeps_the_previous_secret_for_the_overlap_only(pool: PgPool) {
    let env = env(pool).await;
    let created = create(&env, ClientType::Confidential).await;
    let id = created.application.application.id;
    let first = created.client_secret.unwrap();

    let second = rotate(&env, id).await.unwrap().value;
    assert!(verifies(&env, id, &first).await);
    assert!(verifies(&env, id, &second).await);

    let third = rotate(&env, id).await.unwrap().value;
    assert!(!verifies(&env, id, &first).await);
    assert!(verifies(&env, id, &second).await);
    assert!(verifies(&env, id, &third).await);

    // A secret verifies for its own client only.
    let other = create(&env, ClientType::Confidential).await;
    assert!(!verifies(&env, other.application.application.id, &third).await);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_public_client_has_no_secret_to_rotate(pool: PgPool) {
    let env = env(pool).await;
    let created = create(&env, ClientType::Public).await;
    assert!(created.client_secret.is_none());
    assert!(matches!(
        rotate(&env, created.application.application.id).await,
        Err(Error::InvalidInput)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn deleting_an_application_deletes_its_rule(pool: PgPool) {
    let env = env(pool).await;
    let id = create(&env, ClientType::Confidential)
        .await
        .application
        .application
        .id;
    env.applications
        .process(DeleteApplication {
            guard: write_guard(&env).await,
            id,
        })
        .await
        .unwrap();
    let read = prove::<_, Allowed<connection::permissions::ReadApplications, Organization>>(
        Action::new(caller(env.admin), Organization),
        &env.resolver,
        CheckOrder::Sequential,
    )
    .await
    .unwrap();
    assert!(matches!(
        env.applications
            .process(GetApplication { guard: read, id })
            .await,
        Err(Error::NotFound)
    ));
    assert_eq!(
        check(&env, env.admin, id).await,
        AccessDecision::Deny(DenyReason::UnknownResource)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_member_launches_only_the_applications_that_admit_it(pool: PgPool) {
    let env = env(pool).await;
    let open = create(&env, ClientType::Public)
        .await
        .application
        .application
        .id;
    let closed = create(&env, ClientType::Public)
        .await
        .application
        .application
        .id;
    let guard = prove::<_, OwnerOr<WriteAccessRules, ResourceObject>>(
        Action::new(
            caller(env.admin),
            ResourceObject(application_resource(open)),
        ),
        &env.resolver,
        CheckOrder::Sequential,
    )
    .await
    .unwrap();
    env.rules
        .process(SetAccessRule {
            guard,
            everyone: true,
            groups: Vec::new(),
            roles: Vec::new(),
        })
        .await
        .unwrap();

    let alice = member(&env.pool, "alice").await;
    let own = prove::<_, IsSelf<PermissionResolver>>(
        Action::new(caller(alice), MemberObject(alice)),
        &env.resolver,
        CheckOrder::Sequential,
    )
    .await
    .unwrap();
    let launchable = env
        .portal
        .process(ListLaunchableApplications { guard: own })
        .await
        .unwrap();
    let ids: Vec<ApplicationId> = launchable.iter().map(|app| app.id).collect();
    assert_eq!(ids, [open]);
    assert_ne!(open, closed);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_host_is_protected_for_one_application_at_a_time(pool: PgPool) {
    let env = env(pool).await;
    let first = create_proxy(&env, &["a.example.com"]).await.unwrap();
    let first = first.application.application.id;
    assert!(matches!(
        create_proxy(&env, &["b.example.com", "a.example.com"]).await,
        Err(Error::InvalidInput)
    ));

    // Moving the first application off the host frees it.
    let updated = env
        .applications
        .process(UpdateApplication {
            guard: write_guard(&env).await,
            id: first,
            spec: proxy_spec(&["c.example.com", "b.example.com"]),
        })
        .await
        .unwrap();
    assert_eq!(hosts(&updated.settings), ["b.example.com", "c.example.com"]);
    assert!(matches!(
        create_proxy(&env, &["b.example.com"]).await,
        Err(Error::InvalidInput)
    ));
    let second = create_proxy(&env, &["a.example.com"]).await.unwrap();
    assert_eq!(hosts(&second.application.settings), ["a.example.com"]);
    assert_eq!(second.client_secret, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_application_keeps_its_protocol(pool: PgPool) {
    let env = env(pool).await;
    let proxy = create_proxy(&env, &["a.example.com"])
        .await
        .unwrap()
        .application
        .application
        .id;
    let oidc = create(&env, ClientType::Public)
        .await
        .application
        .application
        .id;
    for (id, spec) in [(proxy, spec()), (oidc, proxy_spec(&["b.example.com"]))] {
        let changed = env
            .applications
            .process(UpdateApplication {
                guard: write_guard(&env).await,
                id,
                spec,
            })
            .await;
        assert!(matches!(changed, Err(Error::InvalidInput)));
    }
}

fn saml_spec(entity_id: &str, attributes: &[(&str, &str)]) -> ApplicationSpec {
    ApplicationSpec {
        name: "Nextcloud".to_owned(),
        icon_url: None,
        launch_url: None,
        protocol: ProtocolSpec::Saml(SamlSpec {
            entity_id: entity_id.to_owned(),
            acs_urls: vec!["https://cloud.example.com/acs".to_owned()],
            name_id_format: NameIdFormat::EmailAddress,
            attributes: attributes
                .iter()
                .map(|(name, source)| SamlAttributeSpec {
                    name: (*name).to_owned(),
                    name_format: AttributeNameFormat::Basic,
                    source: (*source).to_owned(),
                })
                .collect(),
            sp_certificate: None,
            slo_url: None,
            slo_binding: SloBinding::Redirect,
        }),
    }
}

async fn create_saml(env: &Env, spec: ApplicationSpec) -> Result<CreatedApplication, Error> {
    env.applications
        .process(CreateApplication {
            guard: write_guard(env).await,
            client_type: None,
            spec,
        })
        .await
}

/// The entity ID and attribute names and sources of a SAML application's
/// view.
fn saml(view: &ProtocolView) -> (&str, Vec<(&str, ClaimSource)>) {
    match view {
        ProtocolView::Saml {
            provider,
            attributes,
        } => (
            &provider.entity_id,
            attributes
                .iter()
                .map(|attribute| (attribute.name.as_str(), attribute.source))
                .collect(),
        ),
        _ => panic!("not a SAML application"),
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_saml_application_keeps_its_provider_and_sorted_attributes(pool: PgPool) {
    let env = env(pool).await;
    let created = create_saml(
        &env,
        saml_spec(
            "https://cloud.example.com/metadata",
            &[("email", "email"), ("cn", "name")],
        ),
    )
    .await
    .unwrap();
    assert_eq!(created.client_secret, None);
    let id = created.application.application.id;
    let read = prove::<_, Allowed<connection::permissions::ReadApplications, Organization>>(
        Action::new(caller(env.admin), Organization),
        &env.resolver,
        CheckOrder::Sequential,
    )
    .await
    .unwrap();
    let view = env
        .applications
        .process(GetApplication { guard: read, id })
        .await
        .unwrap();
    assert_eq!(
        saml(&view.settings),
        (
            "https://cloud.example.com/metadata",
            vec![("cn", ClaimSource::Name), ("email", ClaimSource::Email)]
        )
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_saml_entity_id_belongs_to_one_application(pool: PgPool) {
    let env = env(pool).await;
    let entity_id = "https://cloud.example.com/metadata";
    create_saml(&env, saml_spec(entity_id, &[])).await.unwrap();
    assert!(matches!(
        create_saml(&env, saml_spec(entity_id, &[])).await,
        Err(Error::InvalidInput)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn updating_a_saml_application_replaces_its_attributes(pool: PgPool) {
    let env = env(pool).await;
    let id = create_saml(
        &env,
        saml_spec(
            "https://cloud.example.com/metadata",
            &[("email", "email"), ("cn", "name")],
        ),
    )
    .await
    .unwrap()
    .application
    .application
    .id;
    let updated = env
        .applications
        .process(UpdateApplication {
            guard: write_guard(&env).await,
            id,
            spec: saml_spec("https://cloud.example.com/sp", &[("uid", "sub")]),
        })
        .await
        .unwrap();
    assert_eq!(
        saml(&updated.settings),
        (
            "https://cloud.example.com/sp",
            vec![("uid", ClaimSource::Sub)]
        )
    );
    let (count,): (i64,) = sqlx::query_as(
        r#"SELECT count(*) FROM "connection"."saml_attribute" WHERE "application_id" = $1"#,
    )
    .bind(id.0)
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
    let changed = env
        .applications
        .process(UpdateApplication {
            guard: write_guard(&env).await,
            id,
            spec: proxy_spec(&["cloud.example.com"]),
        })
        .await;
    assert!(matches!(changed, Err(Error::InvalidInput)));
}
