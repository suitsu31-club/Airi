//! `ClientSecretService`: the secrets confidential OIDC clients
//! authenticate with.
//!
//! A secret is shown once, when it is issued; `connection.oidc_client_secret`
//! holds its hash. Rotating issues a new secret and lets the newest
//! unexpired one live on for an overlap, so a client can switch without
//! downtime; every older secret is deleted, so at most two are valid.

use crate::entities::db::application::ApplicationId;
use crate::entities::db::client_secret::{
    ClientSecretEntity, ClientSecretsOf, DeleteClientSecretsExcept, FindClientSecretByHash,
    InsertClientSecret, SetClientSecretExpiry, is_live,
};
use crate::entities::db::oidc_client::{ClientType, LockOidcClient, OidcClientEntity};
use crate::events::application::ClientSecretRotated;
use crate::services::application::WriteApplicationsGuard;
use crate::services::{bail, now_utc, try_run};
use crate::utils::token::{self, CLIENT_SECRET_PREFIX, MAX_TOKEN_LEN, TokenHash};
use base::Error;
use kanau::processor::Processor;
use membership::services::authz_cache::committed;
use sqlx::Postgres;
use std::time::Duration;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::{Db, ReadWrite, tx_effect};
use wakuwaku::iggy::Publisher;

/// The longest overlap of a rotation.
const MAX_OVERLAP: Duration = Duration::from_secs(7 * 24 * 3600);

/// Rotates and verifies client secrets.
#[derive(Clone)]
pub struct ClientSecretService {
    db: Db<PgSource, ReadWrite>,
    publisher: Publisher,
}

impl ClientSecretService {
    pub const fn new(db: Db<PgSource, ReadWrite>, publisher: Publisher) -> Self {
        Self { db, publisher }
    }
}

/// Issue a new secret to a confidential client, and make its newest
/// unexpired secret expire `overlap` from now (at once for zero), never
/// later than it already would; every older secret is deleted.
/// `InvalidInput` for a public client or an overlap over 7 days;
/// `NotFound` if the application doesn't exist.
pub struct RotateClientSecret {
    pub guard: WriteApplicationsGuard,
    pub application: ApplicationId,
    pub overlap: Duration,
}

/// A secret just issued, and its value. The value is shown only here.
#[derive(Debug)]
pub struct IssuedClientSecret {
    pub secret: ClientSecretEntity,
    pub value: String,
}

/// Whether `value` is an unexpired secret of `application`. Unguarded: for
/// the token endpoint only.
pub struct VerifyClientSecret {
    pub application: ApplicationId,
    pub value: String,
}

/// When a rotated-out secret expires: `overlap` after `now`, or at its own
/// expiry `current` if that is earlier. `None` past the dates `time`
/// represents.
fn rotated_expiry(
    current: Option<PrimitiveDateTime>,
    now: PrimitiveDateTime,
    overlap: time::Duration,
) -> Option<PrimitiveDateTime> {
    let end = now.checked_add(overlap)?;
    Some(current.map_or(end, |current| current.min(end)))
}

/// What a rotation stores.
struct Rotation {
    application: ApplicationId,
    now: PrimitiveDateTime,
    overlap: time::Duration,
    new_hash: TokenHash,
}

enum RotateClientSecretFlow {
    Start(Rotation),
    End(TxEnd<RotateClientSecretFlow>),
}

tx_effect! {
    enum RotateClientSecretEffect { write OidcClientEntity, write ClientSecretEntity }
}

impl From<TxEnd<RotateClientSecretFlow>> for RotateClientSecretFlow {
    fn from(end: TxEnd<RotateClientSecretFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for RotateClientSecretFlow {
    type Capability = RotateClientSecretEffect;
    type Database = Postgres;
    type Commit = ClientSecretEntity;
    type Abort = Error;
    type Report = ();

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let rotation = match state {
            Self::Start(rotation) => rotation,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let application_id = rotation.application;
        match try_run!(tx, LockOidcClient { application_id }) {
            None => bail!(tx, Error::NotFound),
            Some(client) if client.client_type == ClientType::Public => {
                bail!(tx, Error::InvalidInput)
            }
            Some(_) => {}
        }
        let secrets = try_run!(tx, ClientSecretsOf { application_id });
        let newest = secrets
            .into_iter()
            .find(|secret| is_live(secret.expires_at, rotation.now));
        try_run!(
            tx,
            DeleteClientSecretsExcept {
                application_id,
                keep: newest.as_ref().map_or(Uuid::nil(), |secret| secret.id),
            }
        );
        if let Some(newest) = newest {
            let Some(expires_at) =
                rotated_expiry(newest.expires_at, rotation.now, rotation.overlap)
            else {
                bail!(tx, Error::InvalidInput);
            };
            try_run!(
                tx,
                SetClientSecretExpiry {
                    id: newest.id,
                    expires_at,
                }
            );
        }
        let secret = try_run!(
            tx,
            InsertClientSecret {
                id: Uuid::now_v7(),
                application_id,
                secret_hash: rotation.new_hash,
                now: rotation.now,
            }
        );
        tx.end(Self::End(TxEnd::Commit {
            output: secret,
            report: (),
        }))
        .await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

impl Processor<RotateClientSecret> for ClientSecretService {
    type Output = IssuedClientSecret;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RotateClientSecret) -> Result<IssuedClientSecret, Error> {
        if input.overlap > MAX_OVERLAP {
            return Err(Error::InvalidInput);
        }
        let overlap = time::Duration::try_from(input.overlap).map_err(|_| Error::InvalidInput)?;
        let value = token::generate(CLIENT_SECRET_PREFIX);
        let secret = committed(
            self.db
                .process(Transaction(RotateClientSecretFlow::Start(Rotation {
                    application: input.application,
                    now: now_utc()?,
                    overlap,
                    new_hash: token::hash(&value),
                })))
                .await,
        )?;
        self.publisher
            .publish(ClientSecretRotated {
                application_id: input.application.0,
                secret_id: secret.id,
            })
            .await?;
        Ok(IssuedClientSecret { secret, value })
    }
}

impl Processor<VerifyClientSecret> for ClientSecretService {
    type Output = bool;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: VerifyClientSecret) -> Result<bool, Error> {
        if input.value.len() > MAX_TOKEN_LEN {
            return Ok(false);
        }
        let Some(secret) = self
            .db
            .process(FindClientSecretByHash {
                secret_hash: token::hash(&input.value),
            })
            .await?
        else {
            return Ok(false);
        };
        Ok(secret.application_id == input.application && is_live(secret.expires_at, now_utc()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn a_rotated_out_secret_expires_after_the_overlap_or_sooner() {
        let now = datetime!(2026-12-01 00:00);
        let hour = time::Duration::hours(1);
        assert_eq!(rotated_expiry(None, now, hour), Some(now + hour));
        let sooner = now + time::Duration::minutes(5);
        assert_eq!(rotated_expiry(Some(sooner), now, hour), Some(sooner));
        assert_eq!(
            rotated_expiry(Some(now + hour + hour), now, hour),
            Some(now + hour)
        );
        assert_eq!(rotated_expiry(None, now, time::Duration::ZERO), Some(now));
        assert_eq!(rotated_expiry(None, PrimitiveDateTime::MAX, hour), None);
    }
}
