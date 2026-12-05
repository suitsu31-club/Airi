//! Loading and updating [`ModuleConfig`] values.
//!
//! Reads go through Redis and fall back to PostgreSQL on a miss; an update
//! writes PostgreSQL and removes the Redis key, so every replica reloads it.
//!
//! [`ConfigEntry`] erases the type of a [`ModuleConfig`], so each module can
//! list its settings in one `config::CONFIGS` slice that `manage-tool` seeds,
//! reads and writes by key.

use crate::ModuleConfig;
use crate::entities::db::config::{
    FindModuleConfig, InsertDefaultModuleConfig, UpsertModuleConfig,
};
use crate::entities::redis::RedisDb;
use crate::entities::redis::config::{CachedModuleConfig, MODULE_CONFIG_CACHE};
use kanau::message::{DeserializeError, SerializeError};
use kanau::processor::Processor;
use std::marker::PhantomData;
use std::pin::Pin;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};

/// Load the current value of `T`: `T::default()` while no value is stored.
pub struct LoadConfig<T: ModuleConfig>(PhantomData<fn() -> T>);

impl<T: ModuleConfig> LoadConfig<T> {
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<T: ModuleConfig> Default for LoadConfig<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// Store `value` as the current value of `T`.
pub struct UpdateConfig<T: ModuleConfig> {
    pub value: T,
    /// Who changed it; `None` for an operator's CLI.
    pub by: Option<rebac::Caller>,
}

/// Reads configuration. PostgreSQL is only read on a cache miss, so it may be
/// a replica.
#[derive(Clone)]
pub struct ConfigLoader {
    pg: Db<PgSource, ReadOnly>,
    redis: RedisDb<ReadWrite>,
}

impl ConfigLoader {
    pub const fn new(pg: Db<PgSource, ReadOnly>, redis: RedisDb<ReadWrite>) -> Self {
        Self { pg, redis }
    }
}

impl<T: ModuleConfig> Processor<LoadConfig<T>> for ConfigLoader {
    type Output = T;
    type Error = crate::Error;

    #[tracing::instrument(skip_all, err, fields(key))]
    async fn process(&self, _: LoadConfig<T>) -> Result<T, Self::Error> {
        let key = T::full_config_key();
        tracing::Span::current().record("key", key.as_str());

        if let Some(cached) = self.redis.process(MODULE_CONFIG_CACHE.get(&key)).await? {
            match serde_json::from_str(&cached.json) {
                Ok(value) => return Ok(value),
                // Cached by a build with another shape of `T`: reload it.
                Err(error) => tracing::warn!(%error, "discarding an undecodable cached config"),
            }
        }

        let value = self.pg.process(FindModuleConfig::<T>::new()).await?;
        let json = serde_json::to_string(&value).map_err(SerializeError::from)?;
        self.redis
            .process(MODULE_CONFIG_CACHE.put(&key, CachedModuleConfig { json }))
            .await?;
        Ok(value)
    }
}

/// Writes configuration.
#[derive(Clone)]
pub struct ConfigUpdater {
    pg: Db<PgSource, ReadWrite>,
    redis: RedisDb<ReadWrite>,
}

impl ConfigUpdater {
    pub const fn new(pg: Db<PgSource, ReadWrite>, redis: RedisDb<ReadWrite>) -> Self {
        Self { pg, redis }
    }
}

impl<T: ModuleConfig> Processor<UpdateConfig<T>> for ConfigUpdater {
    type Output = ();
    type Error = crate::Error;

    #[tracing::instrument(skip_all, err, fields(key))]
    async fn process(&self, input: UpdateConfig<T>) -> Result<(), Self::Error> {
        let key = T::full_config_key();
        tracing::Span::current().record("key", key.as_str());

        self.pg
            .process(UpsertModuleConfig {
                value: input.value,
                actor: input.by.as_ref().map(|c| (c.subject(), c.credential())),
            })
            .await?;
        self.redis.process(MODULE_CONFIG_CACHE.remove(&key)).await?;
        Ok(())
    }
}

/// An operation of [`ConfigEntry`] on one `T`.
type ErasedOp<'a, O> = Pin<Box<dyn Future<Output = crate::Result<O>> + 'a>>;

/// One [`ModuleConfig`] type with the type erased: a module lists its settings
/// as `pub const CONFIGS: &[ConfigEntry] = &[ConfigEntry::of::<MyConfig>()];`.
#[derive(Debug, Clone, Copy)]
pub struct ConfigEntry {
    full_key: fn() -> String,
    seed: for<'a> fn(&'a Db<PgSource, ReadWrite>) -> ErasedOp<'a, bool>,
    get: for<'a> fn(&'a Db<PgSource, ReadOnly>) -> ErasedOp<'a, serde_json::Value>,
    set: for<'a> fn(&'a ConfigUpdater, &'a str) -> ErasedOp<'a, ()>,
}

impl ConfigEntry {
    pub const fn of<T: ModuleConfig>() -> Self {
        Self {
            full_key: T::full_config_key,
            seed: seed_default::<T>,
            get: get_json::<T>,
            set: set_json::<T>,
        }
    }

    /// [`ModuleConfig::full_config_key`] of the type.
    pub fn full_key(&self) -> String {
        (self.full_key)()
    }

    /// Store the default value unless a value is stored. Outputs whether it
    /// stored one. The effective value does not change, so the cache stays
    /// valid.
    pub async fn seed(&self, pg: &Db<PgSource, ReadWrite>) -> crate::Result<bool> {
        (self.seed)(pg).await
    }

    /// The stored value as JSON, or the default while none is stored. Fails
    /// with [`Error::Database`](crate::Error::Database) when the stored value
    /// does not decode as the type.
    pub async fn get(&self, pg: &Db<PgSource, ReadOnly>) -> crate::Result<serde_json::Value> {
        (self.get)(pg).await
    }

    /// Decode `json` as the type and store it through `updater`. Fails with
    /// [`Error::Deserialize`](crate::Error::Deserialize) when `json` is not a
    /// valid value, without storing anything.
    pub async fn set(&self, updater: &ConfigUpdater, json: &str) -> crate::Result<()> {
        (self.set)(updater, json).await
    }
}

fn seed_default<T: ModuleConfig>(pg: &Db<PgSource, ReadWrite>) -> ErasedOp<'_, bool> {
    Box::pin(async move { Ok(pg.process(InsertDefaultModuleConfig::<T>::new()).await?) })
}

fn get_json<T: ModuleConfig>(pg: &Db<PgSource, ReadOnly>) -> ErasedOp<'_, serde_json::Value> {
    Box::pin(async move {
        let value = pg.process(FindModuleConfig::<T>::new()).await?;
        Ok(serde_json::to_value(value).map_err(SerializeError::from)?)
    })
}

fn set_json<'a, T: ModuleConfig>(updater: &'a ConfigUpdater, json: &'a str) -> ErasedOp<'a, ()> {
    Box::pin(async move {
        let value: T = serde_json::from_str(json).map_err(DeserializeError::from)?;
        updater.process(UpdateConfig { value, by: None }).await
    })
}
