//! Authorization codes: redeemed once, spent by a failed attempt, decided
//! between concurrent redemptions, and a reuse told apart from an unknown
//! code.
//!
//! Needs Redis (`REDIS_URL`, default `redis://127.0.0.1:6379`).

use base::entities::redis::RedisDb;
use connection::entities::db::application::ApplicationId;
use connection::entities::redis::authorization::CodeState;
use connection::services::authorization_code::{
    AuthorizationCodeService, IssueCode, RedeemCode, RedeemError,
};
use kanau::processor::Processor;
use uuid::Uuid;
use wakuwaku::entity::redis::RedisSource;
use wakuwaku::entity::{Db, ReadWrite};

/// RFC 7636, Appendix B.
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
const REDIRECT_URI: &str = "https://rp.example/cb";

async fn codes() -> AuthorizationCodeService {
    let connection = redis::Client::open(
        std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".into()),
    )
    .unwrap()
    .get_connection_manager()
    .await
    .unwrap();
    let redis: RedisDb<ReadWrite> = Db::new(RedisSource::new(connection));
    AuthorizationCodeService::new(redis)
}

/// A fresh code for a fresh client; its grant and its client.
async fn issue(codes: &AuthorizationCodeService) -> (String, Uuid, ApplicationId) {
    issue_with(codes, Some(CHALLENGE)).await
}

/// As [`issue`], for a request that carried `challenge`.
async fn issue_with(
    codes: &AuthorizationCodeService,
    challenge: Option<&str>,
) -> (String, Uuid, ApplicationId) {
    let grant = Uuid::now_v7();
    let client = ApplicationId(Uuid::now_v7());
    let code = codes
        .process(IssueCode {
            grant: CodeState {
                grant_id: grant,
                application_id: client.0,
                redirect_uri: REDIRECT_URI.to_owned(),
                code_challenge: challenge.map(str::to_owned),
                scopes: vec!["openid".to_owned()],
                nonce: None,
                member_id: Uuid::now_v7(),
                session_id: Uuid::now_v7(),
                auth_time_unix_ms: 0,
                auth_methods: vec!["passkey".to_owned()],
            },
        })
        .await
        .unwrap();
    (code, grant, client)
}

async fn redeem(
    codes: &AuthorizationCodeService,
    code: &str,
    client: ApplicationId,
    verifier: &str,
) -> Result<CodeState, RedeemError> {
    redeem_with(codes, code, client, Some(verifier)).await
}

async fn redeem_with(
    codes: &AuthorizationCodeService,
    code: &str,
    client: ApplicationId,
    verifier: Option<&str>,
) -> Result<CodeState, RedeemError> {
    codes
        .process(RedeemCode {
            code: code.to_owned(),
            client,
            redirect_uri: REDIRECT_URI.to_owned(),
            code_verifier: verifier.map(str::to_owned),
        })
        .await
}

#[tokio::test]
async fn a_code_is_redeemed_once() {
    let codes = codes().await;
    let (code, grant, client) = issue(&codes).await;
    assert!(code.starts_with("azc_"));
    let redeemed = redeem(&codes, &code, client, VERIFIER).await.unwrap();
    assert_eq!(redeemed.grant_id, grant);
    assert!(matches!(
        redeem(&codes, &code, client, VERIFIER).await,
        Err(RedeemError::Reused { grant: reused }) if reused == grant
    ));
}

#[tokio::test]
async fn a_failed_attempt_spends_the_code() {
    let codes = codes().await;
    let (code, grant, client) = issue(&codes).await;
    let wrong = "A".repeat(43);
    assert!(matches!(
        redeem(&codes, &code, client, &wrong).await,
        Err(RedeemError::Invalid)
    ));
    assert!(matches!(
        redeem(&codes, &code, client, VERIFIER).await,
        Err(RedeemError::Reused { grant: reused }) if reused == grant
    ));

    // Another client is refused the same way.
    let (code, _, _) = issue(&codes).await;
    assert!(matches!(
        redeem(&codes, &code, ApplicationId(Uuid::now_v7()), VERIFIER).await,
        Err(RedeemError::Invalid)
    ));
}

#[tokio::test]
async fn of_two_concurrent_redemptions_one_wins() {
    let codes = codes().await;
    let (code, _, client) = issue(&codes).await;
    let (a, b) = tokio::join!(
        redeem(&codes, &code, client, VERIFIER),
        redeem(&codes, &code, client, VERIFIER)
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    assert!(matches!(
        a.err().or(b.err()),
        Some(RedeemError::Reused { .. })
    ));
}

#[tokio::test]
async fn an_unknown_code_is_invalid() {
    let codes = codes().await;
    let client = ApplicationId(Uuid::now_v7());
    assert!(matches!(
        redeem(&codes, "azc_unknown", client, VERIFIER).await,
        Err(RedeemError::Invalid)
    ));
    assert!(matches!(
        redeem(&codes, &"x".repeat(65), client, VERIFIER).await,
        Err(RedeemError::Invalid)
    ));
}

#[tokio::test]
async fn a_code_without_a_challenge_takes_no_verifier() {
    let codes = codes().await;
    let (code, grant, client) = issue_with(&codes, None).await;
    let redeemed = redeem_with(&codes, &code, client, None).await.unwrap();
    assert_eq!(redeemed.grant_id, grant);

    // A verifier for a code issued without a challenge is a downgrade.
    let (code, _, client) = issue_with(&codes, None).await;
    assert!(matches!(
        redeem(&codes, &code, client, VERIFIER).await,
        Err(RedeemError::Invalid)
    ));

    // A code issued with a challenge needs its verifier.
    let (code, _, client) = issue(&codes).await;
    assert!(matches!(
        redeem_with(&codes, &code, client, None).await,
        Err(RedeemError::Invalid)
    ));
}
