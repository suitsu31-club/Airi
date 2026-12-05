//! `ServiceAccountSecretService`: the secrets service accounts authenticate
//! with.
//!
//! A secret is shown once, when it is issued or rotated in;
//! `auth.service_account_secret` holds its hash. A service account may hold
//! several, each with a name, an optional expiry and the time it was last
//! used. Rotating issues a replacement with the same name and lets the old
//! secret live on for an overlap, so clients can switch without downtime.
//! The account's state is not checked here: authenticating a request is.
//!
//! Verifying a secret reads [`SECRET_CACHE`] first; a miss reads the row,
//! records the use in `last_used_at`, and caches the secret for 60 s.

use crate::entities::db::service_account_secret::{
    DeleteSecret, FindSecretByHash, InsertSecret, ListSecretsOfServiceAccount, LockSecret,
    ServiceAccountSecretEntity, SetSecretExpiry, TouchSecret,
};
use crate::entities::redis::secret::{CachedSecret, SECRET_CACHE};
use crate::events::audit::{
    SERVICE_ACCOUNT_SECRET_CREATED, SERVICE_ACCOUNT_SECRET_REVOKED, SERVICE_ACCOUNT_SECRET_ROTATED,
};
use crate::permissions::{ReadServiceAccountSecrets, WriteServiceAccountSecrets};
use crate::utils::name::ValidCredentialName;
use crate::utils::time::{unix_ms, utc};
use crate::utils::token::{self, SERVICE_SECRET_PREFIX, TokenHash};
use anyhow::anyhow;
use base::Error;
use base::entities::redis::RedisDb;
use base::events::audit::AuditRecord;
use kanau::processor::Processor;
use membership::entities::db::service_account::ServiceAccountId;
use membership::services::access::{Allowed, Guard, ServiceAccountObject};
use membership::services::authz_cache::committed;
use rebac::Subject;
use sqlx::Postgres;
use std::time::SystemTime;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::{Db, ReadWrite, tx_effect};
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::Proven;

/// Issues, rotates, lists, revokes and verifies service-account secrets.
#[derive(Clone)]
pub struct ServiceAccountSecretService {
    db: Db<PgSource, ReadWrite>,
    redis: RedisDb<ReadWrite>,
    publisher: Publisher,
}

impl ServiceAccountSecretService {
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        redis: RedisDb<ReadWrite>,
        publisher: Publisher,
    ) -> Self {
        Self {
            db,
            redis,
            publisher,
        }
    }
}

/// A secret, without its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretView {
    pub id: Uuid,
    pub service_account: ServiceAccountId,
    pub name: String,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC. `None`: never expires.
    pub expires_at: Option<PrimitiveDateTime>,
    /// UTC. `None`: never used. At most a minute behind the last use.
    pub last_used_at: Option<PrimitiveDateTime>,
}

impl From<ServiceAccountSecretEntity> for SecretView {
    fn from(row: ServiceAccountSecretEntity) -> Self {
        Self {
            id: row.id,
            service_account: row.service_account_id,
            name: row.name,
            created_at: row.created_at,
            expires_at: row.expires_at,
            last_used_at: row.last_used_at,
        }
    }
}

/// A secret just issued, and its value. The value is shown only here.
pub struct IssuedSecret {
    pub secret: SecretView,
    pub value: String,
}

type Write = Allowed<WriteServiceAccountSecrets, ServiceAccountObject>;

/// Issue a secret to the guard's service account. `InvalidInput` if
/// `expires_at` is not in the future; `NotFound` for an unknown account.
pub struct CreateSecret {
    pub guard: Guard<ServiceAccountObject, Write>,
    pub name: Proven<String, ValidCredentialName>,
    /// UTC. `None`: never expires.
    pub expires_at: Option<PrimitiveDateTime>,
}

/// The secrets of the guard's service account, newest first, expired ones
/// included.
pub struct ListSecrets {
    pub guard:
        Guard<ServiceAccountObject, Allowed<ReadServiceAccountSecrets, ServiceAccountObject>>,
}

/// Issue a replacement for `secret` with its name, and make the old secret
/// expire `overlap` from now (at once for zero), never later than it already
/// would. `InvalidInput` if `expires_at` is not in the future; `NotFound` if
/// the account has no such secret.
pub struct RotateSecret {
    pub guard: Guard<ServiceAccountObject, Write>,
    pub secret: Uuid,
    pub overlap: std::time::Duration,
    /// UTC. When the replacement expires; `None`: never.
    pub expires_at: Option<PrimitiveDateTime>,
}

/// Revoke `secret` at once. `NotFound` if the account has no such secret.
pub struct RevokeSecret {
    pub guard: Guard<ServiceAccountObject, Write>,
    pub secret: Uuid,
}

/// The unexpired secret `value` is, if any. Unguarded: for the
/// authentication path only.
pub struct VerifySecret {
    pub value: String,
}

/// A valid secret, as the authentication path needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerifiedSecret {
    pub id: Uuid,
    pub service_account: ServiceAccountId,
}

fn now_utc() -> Result<PrimitiveDateTime, Error> {
    utc(SystemTime::now()).ok_or_else(|| Error::Io(anyhow!("time out of range")))
}

/// `InvalidInput` unless `expires_at` is unset or after `now`.
fn check_expiry(
    expires_at: Option<PrimitiveDateTime>,
    now: PrimitiveDateTime,
) -> Result<(), Error> {
    match expires_at {
        Some(at) if at <= now => Err(Error::InvalidInput),
        _ => Ok(()),
    }
}

/// When a rotated-out secret expires: `overlap` after `now`, or at its own
/// expiry `current` if that is earlier. `None` past the dates `time`
/// represents.
pub(crate) fn rotated_expiry(
    current: Option<PrimitiveDateTime>,
    now: PrimitiveDateTime,
    overlap: time::Duration,
) -> Option<PrimitiveDateTime> {
    let end = now.checked_add(overlap)?;
    Some(current.map_or(end, |current| current.min(end)))
}

impl ServiceAccountSecretService {
    /// Forget the cached secret hashed as `hash`.
    async fn forget(&self, hash: &TokenHash, secret: Uuid) {
        if let Err(error) = self.redis.process(SECRET_CACHE.remove(hash)).await {
            // The entry expires within a minute anyway.
            tracing::error!(%error, %secret, "could not drop a cached secret");
        }
    }
}

impl Processor<CreateSecret> for ServiceAccountSecretService {
    type Output = IssuedSecret;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CreateSecret) -> Result<IssuedSecret, Error> {
        let now = now_utc()?;
        check_expiry(input.expires_at, now)?;
        let value = token::generate(SERVICE_SECRET_PREFIX);
        let action = input.guard.subject();
        let service_account = action.object.0;
        let row = self
            .db
            .process(InsertSecret {
                id: Uuid::now_v7(),
                service_account_id: service_account,
                name: input.name.subject().clone(),
                secret_hash: token::hash(&value),
                at: now,
                expires_at: input.expires_at,
            })
            .await
            .map_err(|error| match &error {
                sqlx::Error::Database(db) if db.is_foreign_key_violation() => Error::NotFound,
                _ => Error::from(error),
            })?;
        AuditRecord::new(SERVICE_ACCOUNT_SECRET_CREATED)
            .caller(&action.caller)
            .subject(Subject::ServiceAccount(service_account.0))
            .detail("secret_id", row.id.to_string())
            .publish(&self.publisher)
            .await?;
        Ok(IssuedSecret {
            secret: row.into(),
            value,
        })
    }
}

impl Processor<ListSecrets> for ServiceAccountSecretService {
    type Output = Vec<SecretView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListSecrets) -> Result<Vec<SecretView>, Error> {
        let rows = self
            .db
            .process(ListSecretsOfServiceAccount {
                service_account_id: input.guard.subject().object.0,
            })
            .await?;
        Ok(rows.into_iter().map(SecretView::from).collect())
    }
}

/// What a rotation needs once the old secret is locked.
struct Rotation {
    service_account: ServiceAccountId,
    old: Uuid,
    now: PrimitiveDateTime,
    overlap: time::Duration,
    new_hash: TokenHash,
    expires_at: Option<PrimitiveDateTime>,
}

/// What a rotation did: the replacement, and the hash of the old secret.
struct Rotated {
    new: ServiceAccountSecretEntity,
    old_hash: TokenHash,
}

enum RotateFlow {
    Start(Rotation),
    End(TxEnd<RotateFlow>),
}

tx_effect! {
    enum RotateEffect { write ServiceAccountSecretEntity }
}

impl From<TxEnd<RotateFlow>> for RotateFlow {
    fn from(end: TxEnd<RotateFlow>) -> Self {
        Self::End(end)
    }
}

const fn rollback(error: Error) -> TxEnd<RotateFlow> {
    TxEnd::Rollback {
        output: error,
        report: (),
    }
}

impl TxFlow for RotateFlow {
    type Capability = RotateEffect;
    type Database = Postgres;
    type Commit = Rotated;
    type Abort = Error;
    type Report = ();

    async fn step(tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let rotation = match state {
            Self::Start(rotation) => rotation,
            end @ Self::End(_) => return tx.end(end).await,
        };
        let (tx, old) = tx
            .run(LockSecret {
                id: rotation.old,
                service_account_id: rotation.service_account,
            })
            .await;
        let old = match old {
            Ok(Some(old)) => old,
            Ok(None) => return tx.end(Self::End(rollback(Error::NotFound))).await,
            Err(error) => return tx.end(Self::End(rollback(error.into()))).await,
        };
        let Some(old_expires_at) = rotated_expiry(old.expires_at, rotation.now, rotation.overlap)
        else {
            return tx.end(Self::End(rollback(Error::InvalidInput))).await;
        };
        let (tx, new) = tx
            .run(InsertSecret {
                id: Uuid::now_v7(),
                service_account_id: rotation.service_account,
                name: old.name,
                secret_hash: rotation.new_hash,
                at: rotation.now,
                expires_at: rotation.expires_at,
            })
            .await;
        let new = match new {
            Ok(new) => new,
            Err(error) => return tx.end(Self::End(rollback(error.into()))).await,
        };
        let (tx, expired) = tx
            .run(SetSecretExpiry {
                id: old.id,
                expires_at: old_expires_at,
            })
            .await;
        let end = match expired {
            Ok(()) => TxEnd::Commit {
                output: Rotated {
                    new,
                    old_hash: old.secret_hash,
                },
                report: (),
            },
            Err(error) => rollback(error.into()),
        };
        tx.end(Self::End(end)).await
    }

    fn finished(self) -> Either<Self, TxEnd<Self>> {
        match self {
            Self::End(end) => Either::Right(end),
            state => Either::Left(state),
        }
    }
}

impl Processor<RotateSecret> for ServiceAccountSecretService {
    type Output = IssuedSecret;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RotateSecret) -> Result<IssuedSecret, Error> {
        let now = now_utc()?;
        check_expiry(input.expires_at, now)?;
        let overlap = time::Duration::try_from(input.overlap).map_err(|_| Error::InvalidInput)?;
        let value = token::generate(SERVICE_SECRET_PREFIX);
        let action = input.guard.subject();
        let service_account = action.object.0;
        let rotated = committed(
            self.db
                .process(Transaction(RotateFlow::Start(Rotation {
                    service_account,
                    old: input.secret,
                    now,
                    overlap,
                    new_hash: token::hash(&value),
                    expires_at: input.expires_at,
                })))
                .await,
        )?;
        self.forget(&rotated.old_hash, input.secret).await;
        AuditRecord::new(SERVICE_ACCOUNT_SECRET_ROTATED)
            .caller(&action.caller)
            .subject(Subject::ServiceAccount(service_account.0))
            .detail("secret_id", rotated.new.id.to_string())
            .detail("rotated_secret_id", input.secret.to_string())
            .publish(&self.publisher)
            .await?;
        Ok(IssuedSecret {
            secret: rotated.new.into(),
            value,
        })
    }
}

impl Processor<RevokeSecret> for ServiceAccountSecretService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RevokeSecret) -> Result<(), Error> {
        let action = input.guard.subject();
        let service_account = action.object.0;
        let hash = self
            .db
            .process(DeleteSecret {
                id: input.secret,
                service_account_id: service_account,
            })
            .await?
            .ok_or(Error::NotFound)?;
        self.forget(&hash, input.secret).await;
        AuditRecord::new(SERVICE_ACCOUNT_SECRET_REVOKED)
            .caller(&action.caller)
            .subject(Subject::ServiceAccount(service_account.0))
            .detail("secret_id", input.secret.to_string())
            .publish(&self.publisher)
            .await?;
        Ok(())
    }
}

impl Processor<VerifySecret> for ServiceAccountSecretService {
    type Output = Option<VerifiedSecret>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: VerifySecret) -> Result<Option<VerifiedSecret>, Error> {
        let hash = token::hash(&input.value);
        let now = now_utc()?;
        if let Some(cached) = self.redis.process(SECRET_CACHE.get(&hash)).await? {
            if cached
                .expires_at_unix_ms
                .is_some_and(|expires_at| expires_at <= unix_ms(now))
            {
                return Ok(None);
            }
            return Ok(Some(VerifiedSecret {
                id: cached.secret_id,
                service_account: ServiceAccountId(cached.service_account_id),
            }));
        }
        let Some(row) = self
            .db
            .process(FindSecretByHash { secret_hash: hash })
            .await?
        else {
            return Ok(None);
        };
        if row.expires_at.is_some_and(|expires_at| expires_at <= now) {
            return Ok(None);
        }
        self.db
            .process(TouchSecret {
                id: row.id,
                at: now,
            })
            .await?;
        self.redis
            .process(SECRET_CACHE.put(
                &hash,
                CachedSecret {
                    secret_id: row.id,
                    service_account_id: row.service_account_id.0,
                    expires_at_unix_ms: row.expires_at.map(unix_ms),
                },
            ))
            .await?;
        Ok(Some(VerifiedSecret {
            id: row.id,
            service_account: row.service_account_id,
        }))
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
    }
}
