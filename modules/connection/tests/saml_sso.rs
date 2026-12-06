//! SAML sign-on and single logout end to end, with a saml-rs service
//! provider as the peer: the sign-in and denied pages, a response the
//! service provider accepts, requests that can't be answered, and a logout
//! request that ends the session at once or after the member confirms.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database), Redis
//! (`REDIS_URL`, default `redis://127.0.0.1:6379`) and Iggy (`IGGY_URL`,
//! default `iggy://iggy:iggy@127.0.0.1:8090`, with the stream `IGGY_STREAM`,
//! default `airi`, and the topics provisioned). The configuration keeps its
//! defaults: Redis is shared by every test database.

use auth::services::authenticate::{Authenticate, AuthenticateError, Authenticator};
use auth::services::secret::ServiceAccountSecretService;
use auth::services::session::{CreateSession, SessionService};
use base::entities::redis::RedisDb;
use base::services::config::ConfigLoader;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use connection::config::Issuer;
use connection::entities::db::application::ApplicationId;
use connection::entities::db::saml_service_provider::{
    InsertSamlServiceProvider, NameIdFormat, SamlServiceProviderEntity, SloBinding,
};
use connection::entities::redis::saml::{SamlDelivery, SamlInput};
use connection::services::application_resource;
use connection::services::authorization::NextKind;
use connection::services::claims::{ClaimsService, NoExtraClaims};
use connection::services::logout::{AnswerLogout, LogoutService};
use connection::services::saml::{idp_entity_id, idp_metadata};
use connection::services::saml_certificate::{ActiveSamlCredential, SamlCertificateService};
use connection::services::saml_slo::{BeginSamlLogout, SamlLogoutService};
use connection::services::saml_sso::{
    BeginSso, ContinueSso, SamlSsoService, SamlStep, TakeDelivery,
};
use connection::services::signing_key::SigningKeyService;
use connection::utils::saml::{certificate_pem, private_key_pem, self_signed_certificate};
use connection::utils::signing_key::generate_rsa_key;
use kanau::processor::Processor;
use membership::entities::db::member::MemberId;
use membership::permissions::WriteAccessRules;
use membership::services::access::{OwnerOr, ResourceObject};
use membership::services::access_rule::{
    AccessRuleService, CreateAccessRule, ResourceAccessService, SetAccessRule,
};
use membership::services::authz_cache::membership_db;
use membership::services::permission_sync::{PermissionSyncService, SyncPermissions};
use membership::services::query::MembershipQueryService;
use membership::services::resolver::PermissionResolver;
use rebac::{Action, AuthMethod, Caller, Subject};
use saml_rs::constants::status_code;
use saml_rs::{
    AcsEndpoint, AssertionSignaturePolicy, AuthnRequest, BrowserInput, CertificatePem, Credentials,
    EntityId, FormField, IdpDescriptor, IsPassive, LogoutRequest, LogoutResponse, LogoutSigning,
    LogoutSubject, MetadataTrustPolicy, NameId, Outbound, PendingAuthnRequest,
    PendingLogoutRequest, PrivateKeyPem, ReplayPolicy, Saml, SamlValidationContext, SloEndpoint,
    Sp, SpConfig, SpValidationPolicy, SsoResponse, SsoSession, StartSlo, StartSso,
};
use sqlx::PgPool;
use std::sync::{Arc, LazyLock};
use std::time::SystemTime;
use time::macros::datetime;
use url::Url;
use uuid::Uuid;
use wakuwaku::deps::iggy::prelude::{Client, IggyClient};
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::{CheckOrder, prove};

const IDENTITY_ADMIN_ROLE: &str = "00000000-0000-7000-8000-000000000002";
/// The default issuer and web origin.
const ISSUER: &str = "http://localhost:8000";
const WEB: &str = "http://localhost:5173";
const SP_ENTITY_ID: &str = "https://sp.example.com/metadata";
const ACS: &str = "https://sp.example.com/acs";
const SLO: &str = "https://sp.example.com/slo";

/// The service provider's signing key (PKCS#8 DER) and certificate (DER):
/// an RSA key is slow to make, and no test changes it.
static SP_KEY: LazyLock<(Vec<u8>, Vec<u8>)> = LazyLock::new(|| {
    let key = generate_rsa_key().unwrap();
    let certificate = self_signed_certificate(&key, datetime!(2026-12-01 00:00))
        .unwrap()
        .0;
    (key, certificate)
});

struct Env {
    pool: PgPool,
    resolver: PermissionResolver,
    sessions: SessionService,
    authenticator: Authenticator,
    access: ResourceAccessService,
    rules: AccessRuleService,
    certificates: SamlCertificateService,
    sso: SamlSsoService,
    slo: SamlLogoutService,
    logout: LogoutService,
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
    let read_only = || Db::<PgSource, ReadOnly>::new(PgSource::new(pool.clone()));
    let pg = || Db::<PgSource, ReadWrite>::new(PgSource::new(pool.clone()));
    let resolver = PermissionResolver::new(read_only(), redis.clone());
    let db = membership_db(pg(), redis.clone());
    PermissionSyncService::new(db.clone())
        .process(SyncPermissions {
            specs: membership::permissions::PERMISSIONS.to_vec(),
        })
        .await
        .unwrap();
    let config = ConfigLoader::new(Db::new(PgSource::new(pool.clone())), redis.clone());
    let sessions = SessionService::new(pg(), redis.clone(), publisher.clone(), config.clone());
    let authenticator = Authenticator::new(
        sessions.clone(),
        ServiceAccountSecretService::new(pg(), redis.clone(), publisher),
        resolver.clone(),
        config.clone(),
    );
    let access = ResourceAccessService::new(db.clone(), resolver.clone());
    let certificates = SamlCertificateService::new(pg(), redis.clone());
    let claims = ClaimsService::new(
        MembershipQueryService::new(read_only()),
        Arc::new(NoExtraClaims),
    );
    Env {
        sso: SamlSsoService::new(
            read_only(),
            redis.clone(),
            config.clone(),
            authenticator.clone(),
            access.clone(),
            certificates.clone(),
            claims.clone(),
        ),
        slo: SamlLogoutService::new(
            read_only(),
            redis.clone(),
            config.clone(),
            authenticator.clone(),
            access.clone(),
            certificates.clone(),
            claims,
            sessions.clone(),
        ),
        logout: LogoutService::new(
            pg(),
            redis.clone(),
            config.clone(),
            SigningKeyService::new(pg(), redis, config),
            authenticator.clone(),
            sessions.clone(),
        ),
        rules: AccessRuleService::new(db),
        certificates,
        authenticator,
        access,
        sessions,
        resolver,
        pool,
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

/// Every active member may use `application`, as an identity admin sets it.
async fn admit_everyone(env: &Env, application: ApplicationId) {
    let admin = member(&env.pool, "admin").await;
    sqlx::query(
        r#"INSERT INTO "membership"."organization_role_grant"
               ("id", "role_id", "role_kind", "subject_id", "subject_kind")
           SELECT $1, "id", "kind", $3, 'member' FROM "membership"."role" WHERE "id" = $2::uuid"#,
    )
    .bind(Uuid::now_v7())
    .bind(IDENTITY_ADMIN_ROLE)
    .bind(admin.0)
    .execute(&env.pool)
    .await
    .unwrap();
    let guard = prove::<_, OwnerOr<WriteAccessRules, ResourceObject>>(
        Action::new(
            caller(admin),
            ResourceObject(application_resource(application)),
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
}

/// A token of a fresh session of `member`.
async fn sign_in(env: &Env, member: MemberId) -> String {
    env.sessions
        .process(CreateSession {
            member,
            methods: vec![AuthMethod::Passkey],
            ip: None,
            user_agent: None,
        })
        .await
        .unwrap()
        .token
}

/// Whether `token` still authenticates.
async fn authenticates(env: &Env, token: &str) -> bool {
    let bearer = token.to_owned();
    match env.authenticator.process(Authenticate { bearer }).await {
        Ok(_) => true,
        Err(AuthenticateError::Rejected(_)) => false,
        Err(AuthenticateError::Internal(error)) => panic!("{error}"),
    }
}

fn validation() -> SamlValidationContext<'static> {
    SamlValidationContext::new(SystemTime::now(), ReplayPolicy::DisabledForCompatibility)
}

/// A saml-rs service provider, which knows this identity provider by its
/// metadata.
struct Peer {
    sp: Saml<Sp>,
    idp: IdpDescriptor,
}

async fn peer(env: &Env) -> Peer {
    let (key, certificate) = &*SP_KEY;
    let sp = Saml::sp(
        SpConfig::builder(EntityId::try_new(SP_ENTITY_ID).unwrap())
            .acs_endpoint(AcsEndpoint::post(ACS).unwrap())
            .slo_endpoint(SloEndpoint::redirect(SLO).unwrap())
            .name_id_format(saml_rs::NameIdFormat::Persistent)
            .credentials(Credentials {
                signing_key: Some(PrivateKeyPem::new(private_key_pem(key))),
                signing_certificate: Some(CertificatePem::new(certificate_pem(certificate))),
                ..Credentials::default()
            })
            .validation(SpValidationPolicy {
                assertions: AssertionSignaturePolicy::RequireSigned,
                ..SpValidationPolicy::recommended()
            })
            .build()
            .unwrap(),
    )
    .unwrap();
    let issuer = Issuer::try_from(ISSUER.to_owned()).unwrap();
    let credential = env
        .certificates
        .process(ActiveSamlCredential)
        .await
        .unwrap();
    let idp = IdpDescriptor::from_metadata_xml_for(
        EntityId::try_new(idp_entity_id(&issuer)).unwrap(),
        &idp_metadata(&issuer, &[credential.certificate]).unwrap(),
        MetadataTrustPolicy::UnsignedForCompatibility,
    )
    .unwrap();
    Peer { sp, idp }
}

/// Register the peer as a `saml` application whose assertion consumer
/// service is `acs` and whose access rule (owned by nobody) admits nobody
/// yet.
async fn application(env: &Env, acs: &str) -> ApplicationId {
    let id = ApplicationId(Uuid::now_v7());
    sqlx::query(
        r#"INSERT INTO "connection"."application" ("id", "name", "protocol")
           VALUES ($1, 'Wiki', 'saml')"#,
    )
    .bind(id.0)
    .execute(&env.pool)
    .await
    .unwrap();
    Db::<PgSource, ReadWrite>::new(PgSource::new(env.pool.clone()))
        .process(InsertSamlServiceProvider {
            provider: SamlServiceProviderEntity {
                application_id: id,
                entity_id: SP_ENTITY_ID.to_owned(),
                acs_urls: vec![acs.to_owned()],
                name_id_format: NameIdFormat::Persistent,
                sp_certificate: Some(SP_KEY.1.clone()),
                slo_url: Some(SLO.to_owned()),
                slo_binding: SloBinding::Redirect,
            },
        })
        .await
        .unwrap();
    env.access
        .process(CreateAccessRule {
            resource: application_resource(id),
            owner: None,
        })
        .await
        .unwrap();
    id
}

/// What the browser carries to this identity provider for `outbound`.
fn input_of<Message>(outbound: &Outbound<Message>) -> SamlInput {
    match outbound.post_form() {
        Ok(form) => SamlInput::Post {
            fields: form
                .fields()
                .iter()
                .map(|field| (field.name().to_owned(), field.value().to_owned()))
                .collect(),
        },
        Err(_) => SamlInput::Redirect {
            query: query_of(outbound.redirect_url().unwrap()),
        },
    }
}

/// The raw query of `url`.
fn query_of(url: &str) -> String {
    url.split_once('?').unwrap().1.to_owned()
}

impl Peer {
    /// Send the browser to `/saml/sso` with a new request.
    async fn begin(
        &self,
        env: &Env,
        start: StartSso,
        session_token: Option<&str>,
    ) -> (PendingAuthnRequest, SamlStep) {
        let started = self.sp.start_sso(&self.idp, start).unwrap();
        let step = env
            .sso
            .process(BeginSso {
                input: input_of::<AuthnRequest>(&started.outbound),
                session_token: session_token.map(str::to_owned),
            })
            .await
            .unwrap();
        (started.pending, step)
    }

    /// Finish the sign-on `pending` with the delivered response.
    fn finish(&self, pending: &PendingAuthnRequest, step: &SamlStep) -> SsoSession {
        let SamlStep::Deliver(SamlDelivery::Post { action, fields }) = step else {
            panic!("expected a posted response, got {step:?}");
        };
        assert_eq!(action, ACS);
        let fields = fields
            .iter()
            .map(|(name, value)| FormField::new(name, value))
            .collect();
        self.sp
            .finish_sso(
                &self.idp,
                pending,
                BrowserInput::<SsoResponse>::post(fields),
                validation(),
            )
            .unwrap()
    }

    /// Send the browser to `/saml/slo` with a request about the member
    /// `named`, signed or not.
    async fn logout(
        &self,
        env: &Env,
        named: MemberId,
        signing: LogoutSigning,
        session_token: Option<&str>,
    ) -> (PendingLogoutRequest, SamlStep) {
        let name_id = NameId::new(named.0.to_string(), Some(saml_rs::NameIdFormat::Persistent));
        let started = self
            .sp
            .start_slo(
                &self.idp,
                LogoutSubject::from_name_id(name_id),
                StartSlo::redirect().signing(signing),
            )
            .unwrap();
        let step = env
            .slo
            .process(BeginSamlLogout {
                input: input_of::<LogoutRequest>(&started.outbound),
                session_token: session_token.map(str::to_owned),
            })
            .await
            .unwrap();
        (started.pending, step)
    }

    /// Finish the logout `pending` with the delivered response.
    fn finish_logout(&self, pending: &PendingLogoutRequest, step: &SamlStep) {
        let SamlStep::Deliver(SamlDelivery::Redirect { location }) = step else {
            panic!("expected a redirected response, got {step:?}");
        };
        assert!(location.starts_with(SLO), "{location}");
        self.sp
            .finish_slo(
                &self.idp,
                pending,
                BrowserInput::<LogoutResponse>::redirect(query_of(location)),
                validation(),
            )
            .unwrap();
    }
}

/// The page `step` sends the browser to.
fn page(step: &SamlStep) -> &str {
    let SamlStep::Redirect(location) = step else {
        panic!("expected a page, got {step:?}");
    };
    location
}

/// The query parameter `name` of `location`.
fn query(location: &str, name: &str) -> String {
    Url::parse(location)
        .unwrap()
        .query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_member_signs_in_is_admitted_and_the_response_is_delivered_once(pool: PgPool) {
    let env = env(pool).await;
    let peer = peer(&env).await;
    let application = application(&env, ACS).await;
    let alice = member(&env.pool, "alice").await;

    let (pending, step) = peer.begin(&env, StartSso::redirect(), None).await;
    let sign_in_page = page(&step);
    assert!(
        sign_in_page.starts_with(&format!("{WEB}/oauth/sign-in?request=smr_")),
        "{sign_in_page}"
    );
    let request = query(sign_in_page, "request");
    let go_on = || ContinueSso {
        request: request.clone(),
        caller: Some(caller(alice)),
    };

    let denied = env.sso.process(go_on()).await.unwrap();
    assert_eq!(denied.kind, NextKind::AccessDenied);
    assert_eq!(
        denied.location,
        format!("{WEB}/oauth/denied?request={request}")
    );

    admit_everyone(&env, application).await;
    let admitted = env.sso.process(go_on()).await.unwrap();
    assert_eq!(admitted.kind, NextKind::Client);
    assert!(
        admitted
            .location
            .starts_with(&format!("{ISSUER}/saml/deliver?id=smd_")),
        "{}",
        admitted.location
    );
    let take = || TakeDelivery {
        id: query(&admitted.location, "id"),
    };
    let delivered = env.sso.process(take()).await.unwrap();
    let session = peer.finish(&pending, &delivered);
    assert_eq!(session.name_id().value(), alice.0.to_string());

    assert_eq!(
        env.sso.process(take()).await.unwrap(),
        SamlStep::Redirect(format!("{WEB}/oauth/error?error=request_expired"))
    );
    // The request is answered: it can't go on again.
    assert!(env.sso.process(go_on()).await.is_err());
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_signed_in_member_gets_the_response_at_once(pool: PgPool) {
    let env = env(pool).await;
    let peer = peer(&env).await;
    let application = application(&env, ACS).await;
    admit_everyone(&env, application).await;
    let alice = member(&env.pool, "alice").await;
    let token = sign_in(&env, alice).await;

    let (pending, step) = peer.begin(&env, StartSso::post(), Some(&token)).await;
    let session = peer.finish(&pending, &step);
    assert_eq!(session.name_id().value(), alice.0.to_string());
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_request_that_cannot_be_answered_ends_on_the_error_page(pool: PgPool) {
    let env = env(pool).await;
    let peer = peer(&env).await;

    let (_, unknown) = peer.begin(&env, StartSso::redirect(), None).await;
    assert_eq!(
        page(&unknown),
        format!("{WEB}/oauth/error?error=unknown_client")
    );

    application(&env, "https://sp.example.com/another-acs").await;
    let (_, unregistered) = peer.begin(&env, StartSso::redirect(), None).await;
    assert_eq!(
        page(&unregistered),
        format!("{WEB}/oauth/error?error=invalid_redirect_uri")
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_passive_request_fails_at_the_service_provider(pool: PgPool) {
    let env = env(pool).await;
    let peer = peer(&env).await;
    application(&env, ACS).await;

    let passive = StartSso::post().is_passive(IsPassive::Required);
    let (_, step) = peer.begin(&env, passive, None).await;
    let SamlStep::Deliver(SamlDelivery::Post { action, fields }) = step else {
        panic!("expected a posted response, got {step:?}");
    };
    assert_eq!(action, ACS);
    let (_, encoded) = fields
        .iter()
        .find(|(name, _)| name == "SAMLResponse")
        .unwrap();
    let xml = String::from_utf8(STANDARD.decode(encoded).unwrap()).unwrap();
    assert!(xml.contains(status_code::NO_PASSIVE), "{xml}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_logout_request_naming_the_session_member_ends_the_session(pool: PgPool) {
    let env = env(pool).await;
    let peer = peer(&env).await;
    application(&env, ACS).await;
    let alice = member(&env.pool, "alice").await;
    let token = sign_in(&env, alice).await;

    let (pending, step) = peer
        .logout(&env, alice, LogoutSigning::Sign, Some(&token))
        .await;
    peer.finish_logout(&pending, &step);
    assert!(!authenticates(&env, &token).await);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_logout_request_naming_someone_else_is_confirmed_first(pool: PgPool) {
    let env = env(pool).await;
    let peer = peer(&env).await;
    application(&env, ACS).await;
    let alice = member(&env.pool, "alice").await;
    let bob = member(&env.pool, "bob").await;
    let token = sign_in(&env, alice).await;

    let (pending, step) = peer
        .logout(&env, bob, LogoutSigning::Sign, Some(&token))
        .await;
    let sign_out_page = page(&step);
    assert!(
        sign_out_page.starts_with(&format!("{WEB}/oauth/sign-out?request=lgr_")),
        "{sign_out_page}"
    );
    assert!(authenticates(&env, &token).await);

    let session = env
        .authenticator
        .process(Authenticate {
            bearer: token.clone(),
        })
        .await
        .ok();
    let location = env
        .logout
        .process(AnswerLogout {
            request: query(sign_out_page, "request"),
            caller: session,
            confirm: true,
        })
        .await
        .unwrap();
    assert!(
        location.starts_with(&format!("{ISSUER}/saml/deliver?id=smd_")),
        "{location}"
    );
    assert!(!authenticates(&env, &token).await);
    let delivered = env
        .sso
        .process(TakeDelivery {
            id: query(&location, "id"),
        })
        .await
        .unwrap();
    peer.finish_logout(&pending, &delivered);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_unsigned_logout_request_is_refused(pool: PgPool) {
    let env = env(pool).await;
    let peer = peer(&env).await;
    application(&env, ACS).await;
    let alice = member(&env.pool, "alice").await;
    let token = sign_in(&env, alice).await;

    let (_, step) = peer
        .logout(
            &env,
            alice,
            LogoutSigning::DoNotSignForCompatibility,
            Some(&token),
        )
        .await;
    assert_eq!(
        page(&step),
        format!("{WEB}/oauth/error?error=invalid_request")
    );
    assert!(authenticates(&env, &token).await);
}
