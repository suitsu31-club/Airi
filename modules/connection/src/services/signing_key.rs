//! `SigningKeyService`: the RSA keys that sign tokens, and their rotation.
//!
//! One key is active and signs. A rotation creates a pending key, which is
//! published at once and becomes active after the activation delay, so
//! relying parties have fetched it before it signs anything; the key it
//! replaces is retiring, still published, until every token it signed has
//! expired, and then retired. [`plan_rotation`] decides what is due;
//! [`RotateSigningKeys`] (run by the cron job) does it. A table with no
//! active key gets one the first time a key is needed.

use crate::config::{ApplicationConnectionConfig, SigningKeyConfig};
use crate::entities::db::signing_key::{
    Activate, AllSigningKeys, FindSigningKeyInState, FinishRetiring, InsertSigningKey,
    SigningKeyEntity, SigningKeyState, StartRetiring, UnretiredSigningKeys,
};
use crate::entities::redis::document::{DOCUMENTS, JWKS_DOCUMENT};
use crate::permissions::{ReadSigningKeys, WriteSigningKeys};
use crate::services::{bail, now_utc, try_run};
use crate::utils::signing_key::{Jwk, generate_rsa_key, public_jwk};
use anyhow::anyhow;
use base::Error;
use base::entities::redis::RedisDb;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use membership::services::access::{Allowed, Guard};
use membership::services::authz_cache::committed;
use rebac::Organization;
use sqlx::Postgres;
use time::{Duration, PrimitiveDateTime};
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::{Db, ReadWrite, tx_effect};

/// A step of a rotation that is due.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RotationStep {
    /// There is no key at all: create one, active at once.
    CreateActive,
    /// Make `pending` the active key; `active`, if any, starts retiring.
    Promote { pending: Uuid, active: Option<Uuid> },
    /// The active key is due for replacement: create a pending key.
    CreatePending,
    /// These retiring keys signed nothing that is still valid: retire them.
    FinishRetiring(Vec<Uuid>),
}

/// What is due at `now` for `keys`:
///
/// 1. without an active key, promote the pending key if there is one, or
///    create an active key;
/// 2. with both, promote the pending key once it is `activation_delay` old;
/// 3. with an active key and no pending one, create a pending key once the
///    active key has been active for `rotation_period`;
/// 4. independently, retire every retiring key whose `retire_at` has come.
pub fn plan_rotation(
    keys: &[SigningKeyEntity],
    now: PrimitiveDateTime,
    rotation_period: Duration,
    activation_delay: Duration,
) -> Vec<RotationStep> {
    let in_state = |state| keys.iter().find(|key| key.state == state);
    let due = |at: Option<PrimitiveDateTime>, after: Duration| {
        at.and_then(|at| at.checked_add(after))
            .is_some_and(|at| at <= now)
    };
    let mut steps = Vec::new();
    match (
        in_state(SigningKeyState::Active),
        in_state(SigningKeyState::Pending),
    ) {
        (None, Some(pending)) => steps.push(RotationStep::Promote {
            pending: pending.id,
            active: None,
        }),
        (None, None) => steps.push(RotationStep::CreateActive),
        (Some(active), Some(pending)) => {
            if due(Some(pending.created_at), activation_delay) {
                steps.push(RotationStep::Promote {
                    pending: pending.id,
                    active: Some(active.id),
                });
            }
        }
        (Some(active), None) => {
            if due(active.activated_at, rotation_period) {
                steps.push(RotationStep::CreatePending);
            }
        }
    }
    let finished: Vec<Uuid> = keys
        .iter()
        .filter(|key| key.state == SigningKeyState::Retiring && due(key.retire_at, Duration::ZERO))
        .map(|key| key.id)
        .collect();
    if !finished.is_empty() {
        steps.push(RotationStep::FinishRetiring(finished));
    }
    steps
}

/// `secs` seconds; saturated.
fn seconds(secs: u64) -> Duration {
    Duration::seconds(i64::try_from(secs).unwrap_or(i64::MAX))
}

/// Holds the signing keys, rotates them, and publishes their public halves.
#[derive(Clone)]
pub struct SigningKeyService {
    db: Db<PgSource, ReadWrite>,
    redis: RedisDb<ReadWrite>,
    config: ConfigLoader,
}

impl SigningKeyService {
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        redis: RedisDb<ReadWrite>,
        config: ConfigLoader,
    ) -> Self {
        Self { db, redis, config }
    }
}

/// The public halves of every published key: the active one, then the
/// pending one, then the retiring ones. Creates an active key if there is
/// none.
pub struct PublishedSigningKeys;

/// The key that signs tokens now. Creates one if there is none.
pub struct ActiveSigningKey;

/// The keys tokens this provider signed verify with (e.g. an ID token
/// hint): every key not retired yet.
pub struct VerificationKeys;

/// What signs a token: the key's ID (the JWT `kid`) and its PKCS#8 DER.
#[derive(Debug, Clone)]
pub struct SigningKeyMaterial {
    pub id: Uuid,
    pub private_key: Vec<u8>,
}

/// Do whatever [`plan_rotation`] finds due at `now`; whether anything
/// changed.
pub struct RotateSigningKeys {
    pub now: PrimitiveDateTime,
}

/// Start a rotation now: create a pending key unless there is one, and
/// return it. It becomes active after the activation delay.
pub struct StartSigningKeyRotation {
    pub guard: Guard<Organization, Allowed<WriteSigningKeys, Organization>>,
}

/// Every key, newest first.
pub struct ListSigningKeys {
    pub guard: Guard<Organization, Allowed<ReadSigningKeys, Organization>>,
}

/// A key, without its private key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SigningKeyView {
    pub id: Uuid,
    pub state: SigningKeyState,
    /// UTC.
    pub created_at: PrimitiveDateTime,
    /// UTC.
    pub activated_at: Option<PrimitiveDateTime>,
    /// UTC. When a retiring key is retired.
    pub retire_at: Option<PrimitiveDateTime>,
    /// UTC.
    pub retired_at: Option<PrimitiveDateTime>,
    /// UTC. When a pending key becomes active, at the earliest.
    pub activates_at: Option<PrimitiveDateTime>,
}

impl SigningKeyView {
    fn new(key: SigningKeyEntity, activation_delay: Duration) -> Self {
        Self {
            activates_at: (key.state == SigningKeyState::Pending)
                .then(|| key.created_at.checked_add(activation_delay))
                .flatten(),
            id: key.id,
            state: key.state,
            created_at: key.created_at,
            activated_at: key.activated_at,
            retire_at: key.retire_at,
            retired_at: key.retired_at,
        }
    }
}

impl SigningKeyService {
    /// The activation delay in effect.
    async fn activation_delay(&self) -> Result<Duration, Error> {
        let config = self
            .config
            .process(LoadConfig::<SigningKeyConfig>::new())
            .await?;
        Ok(seconds(config.effective_activation_delay_secs()))
    }

    /// Forget the cached JWKS document, so the next request renders the
    /// keys as they are.
    async fn forget_jwks(&self) {
        if let Err(error) = self.redis.process(DOCUMENTS.remove(JWKS_DOCUMENT)).await {
            // The entry expires within a minute anyway.
            tracing::error!(%error, "could not drop the cached JWKS document");
        }
    }

    /// Insert a fresh key in `state` at `now`; `None` if a key in that
    /// state exists already.
    async fn create(
        &self,
        state: SigningKeyState,
        now: PrimitiveDateTime,
    ) -> Result<Option<SigningKeyEntity>, Error> {
        let private_key = tokio::task::spawn_blocking(generate_rsa_key)
            .await
            .map_err(|error| Error::Io(anyhow::Error::new(error)))??;
        Ok(self
            .db
            .process(InsertSigningKey {
                id: Uuid::now_v7(),
                state,
                private_key,
                now,
            })
            .await?)
    }

    /// The active key, created if there is none. Of two replicas creating
    /// one at once, one loses on the unique index and reads the winner's.
    async fn ensure_active(&self) -> Result<SigningKeyEntity, Error> {
        let active = FindSigningKeyInState {
            state: SigningKeyState::Active,
        };
        if let Some(key) = self.db.process(active).await? {
            return Ok(key);
        }
        let key = match self.create(SigningKeyState::Active, now_utc()?).await? {
            Some(key) => key,
            None => self
                .db
                .process(active)
                .await?
                .ok_or_else(|| Error::Io(anyhow!("the active signing key vanished")))?,
        };
        self.forget_jwks().await;
        Ok(key)
    }
}

/// The position of a published key in the JWKS document.
const fn publication_order(state: SigningKeyState) -> u8 {
    match state {
        SigningKeyState::Active => 0,
        SigningKeyState::Pending => 1,
        SigningKeyState::Retiring => 2,
        SigningKeyState::Retired => 3,
    }
}

impl Processor<PublishedSigningKeys> for SigningKeyService {
    type Output = Vec<Jwk>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: PublishedSigningKeys) -> Result<Vec<Jwk>, Error> {
        self.ensure_active().await?;
        let mut keys = self.db.process(UnretiredSigningKeys).await?;
        // Stable: retiring keys stay oldest first.
        keys.sort_by_key(|key| publication_order(key.state));
        keys.iter()
            .filter_map(|key| Some((key.id, key.private_key.as_deref()?)))
            .map(|(id, private_key)| public_jwk(id, private_key))
            .collect()
    }
}

impl Processor<ActiveSigningKey> for SigningKeyService {
    type Output = SigningKeyMaterial;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: ActiveSigningKey) -> Result<SigningKeyMaterial, Error> {
        let key = self.ensure_active().await?;
        let private_key = key
            .private_key
            .ok_or_else(|| Error::Io(anyhow!("the active signing key has no private key")))?;
        Ok(SigningKeyMaterial {
            id: key.id,
            private_key,
        })
    }
}

impl Processor<VerificationKeys> for SigningKeyService {
    type Output = Vec<SigningKeyMaterial>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: VerificationKeys) -> Result<Vec<SigningKeyMaterial>, Error> {
        let keys = self.db.process(UnretiredSigningKeys).await?;
        Ok(keys
            .into_iter()
            .filter_map(|key| {
                Some(SigningKeyMaterial {
                    id: key.id,
                    private_key: key.private_key?,
                })
            })
            .collect())
    }
}

/// A concurrent rotation changed the keys a promotion read.
fn keys_changed() -> Error {
    Error::Io(anyhow!("the signing keys changed during a rotation"))
}

/// What a promotion changes.
struct Promotion {
    pending: Uuid,
    active: Option<Uuid>,
    now: PrimitiveDateTime,
    retire_at: PrimitiveDateTime,
}

enum PromoteFlow {
    Start(Promotion),
    End(TxEnd<PromoteFlow>),
}

tx_effect! {
    enum PromoteEffect { write SigningKeyEntity }
}

impl From<TxEnd<PromoteFlow>> for PromoteFlow {
    fn from(end: TxEnd<PromoteFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for PromoteFlow {
    type Capability = PromoteEffect;
    type Database = Postgres;
    type Commit = ();
    type Abort = Error;
    type Report = ();

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let promotion = match state {
            Self::Start(promotion) => promotion,
            end @ Self::End(_) => return tx.end(end).await,
        };
        // The active key steps down first, so the unique index never sees
        // two active keys.
        if let Some(active) = promotion.active {
            let retiring = try_run!(
                tx,
                StartRetiring {
                    id: active,
                    retire_at: promotion.retire_at,
                }
            );
            if retiring != 1 {
                bail!(tx, keys_changed());
            }
        }
        let activated = try_run!(
            tx,
            Activate {
                id: promotion.pending,
                now: promotion.now,
            }
        );
        if activated != 1 {
            bail!(tx, keys_changed());
        }
        tx.end(Self::End(TxEnd::Commit {
            output: (),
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

impl Processor<RotateSigningKeys> for SigningKeyService {
    type Output = bool;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RotateSigningKeys) -> Result<bool, Error> {
        let now = input.now;
        let connection = self
            .config
            .process(LoadConfig::<ApplicationConnectionConfig>::new())
            .await?;
        let rotation = self
            .config
            .process(LoadConfig::<SigningKeyConfig>::new())
            .await?;
        let keys = self.db.process(UnretiredSigningKeys).await?;
        let steps = plan_rotation(
            &keys,
            now,
            seconds(rotation.rotation_period_secs),
            seconds(rotation.effective_activation_delay_secs()),
        );
        let mut changed = false;
        for step in steps {
            match step {
                RotationStep::CreateActive => {
                    self.ensure_active().await?;
                    changed = true;
                }
                RotationStep::CreatePending => {
                    changed |= self.create(SigningKeyState::Pending, now).await?.is_some();
                }
                RotationStep::Promote { pending, active } => {
                    let retire_at = now
                        .checked_add(seconds(u64::from(connection.max_token_lifetime_secs)))
                        .ok_or(Error::InvalidInput)?;
                    committed(
                        self.db
                            .process(Transaction(PromoteFlow::Start(Promotion {
                                pending,
                                active,
                                now,
                                retire_at,
                            })))
                            .await,
                    )?;
                    changed = true;
                }
                RotationStep::FinishRetiring(ids) => {
                    changed |= self.db.process(FinishRetiring { ids, now }).await? > 0;
                }
            }
        }
        if changed {
            self.forget_jwks().await;
        }
        Ok(changed)
    }
}

impl Processor<StartSigningKeyRotation> for SigningKeyService {
    type Output = SigningKeyView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: StartSigningKeyRotation) -> Result<SigningKeyView, Error> {
        self.ensure_active().await?;
        let pending = FindSigningKeyInState {
            state: SigningKeyState::Pending,
        };
        let key =
            match self.db.process(pending).await? {
                Some(key) => key,
                None => {
                    let created = self.create(SigningKeyState::Pending, now_utc()?).await?;
                    self.forget_jwks().await;
                    match created {
                        Some(key) => key,
                        None => self.db.process(pending).await?.ok_or_else(|| {
                            Error::Io(anyhow!("the pending signing key vanished"))
                        })?,
                    }
                }
            };
        Ok(SigningKeyView::new(key, self.activation_delay().await?))
    }
}

impl Processor<ListSigningKeys> for SigningKeyService {
    type Output = Vec<SigningKeyView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: ListSigningKeys) -> Result<Vec<SigningKeyView>, Error> {
        let delay = self.activation_delay().await?;
        Ok(self
            .db
            .process(AllSigningKeys)
            .await?
            .into_iter()
            .map(|key| SigningKeyView::new(key, delay))
            .collect())
    }
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use time::macros::datetime;

    const NOW: PrimitiveDateTime = datetime!(2026-12-01 00:00);
    const PERIOD: Duration = Duration::days(90);
    const DELAY: Duration = Duration::hours(1);

    fn key(state: SigningKeyState, created_at: PrimitiveDateTime) -> SigningKeyEntity {
        SigningKeyEntity {
            id: Uuid::now_v7(),
            state,
            private_key: (state != SigningKeyState::Retired).then(Vec::new),
            created_at,
            activated_at: (state != SigningKeyState::Pending).then_some(created_at),
            retire_at: None,
            retired_at: None,
        }
    }

    fn retiring(retire_at: PrimitiveDateTime) -> SigningKeyEntity {
        SigningKeyEntity {
            retire_at: Some(retire_at),
            ..key(SigningKeyState::Retiring, NOW - PERIOD)
        }
    }

    fn plan(keys: &[SigningKeyEntity]) -> Vec<RotationStep> {
        plan_rotation(keys, NOW, PERIOD, DELAY)
    }

    #[test]
    fn no_key_creates_an_active_one() {
        assert_eq!(plan(&[]), [RotationStep::CreateActive]);
    }

    #[test]
    fn a_lone_pending_key_is_promoted_at_once() {
        let pending = key(SigningKeyState::Pending, NOW);
        assert_eq!(
            plan(std::slice::from_ref(&pending)),
            [RotationStep::Promote {
                pending: pending.id,
                active: None
            }]
        );
    }

    #[test]
    fn a_pending_key_is_promoted_after_the_activation_delay() {
        let active = key(SigningKeyState::Active, NOW - PERIOD);
        let young = key(SigningKeyState::Pending, NOW - DELAY + Duration::SECOND);
        assert_eq!(plan(&[active.clone(), young]), []);
        let ready = key(SigningKeyState::Pending, NOW - DELAY);
        assert_eq!(
            plan(&[active.clone(), ready.clone()]),
            [RotationStep::Promote {
                pending: ready.id,
                active: Some(active.id)
            }]
        );
    }

    #[test]
    fn an_old_active_key_gets_a_pending_successor() {
        let young = key(SigningKeyState::Active, NOW - PERIOD + Duration::SECOND);
        assert_eq!(plan(&[young]), []);
        let due = key(SigningKeyState::Active, NOW - PERIOD);
        assert_eq!(plan(&[due]), [RotationStep::CreatePending]);
    }

    #[test]
    fn retiring_keys_retire_when_their_time_comes() {
        let active = key(SigningKeyState::Active, NOW);
        let done = retiring(NOW);
        let waiting = retiring(NOW + Duration::SECOND);
        assert_eq!(
            plan(&[active, done.clone(), waiting]),
            [RotationStep::FinishRetiring(vec![done.id])]
        );
    }

    #[test]
    fn steps_combine() {
        let done = retiring(NOW - Duration::SECOND);
        assert_eq!(
            plan(std::slice::from_ref(&done)),
            [
                RotationStep::CreateActive,
                RotationStep::FinishRetiring(vec![done.id])
            ]
        );
    }
}
