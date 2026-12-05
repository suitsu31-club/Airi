//! The `base.module_config` table: one JSON value per [`ModuleConfig`] key.

use super::audit_record::{AuditRecordEntity, kind};
use sqlx::PgConnection;
use sqlx::types::Json;
use std::marker::PhantomData;
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Entity, Execute, Query, Read, Write};

/// A row of `base.module_config`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ModuleConfigEntity {
    pub key: String,
    pub value: Json<serde_json::Value>,
    /// UTC.
    pub last_updated_at: PrimitiveDateTime,
}

impl Entity for ModuleConfigEntity {}

/// A typed setting an operator can change, stored as JSON under
/// [`full_config_key`](Self::full_config_key).
///
/// [`Default`] is the value in effect while no row exists.
pub trait ModuleConfig:
    serde::Serialize + for<'de> serde::Deserialize<'de> + Default + Send + Sync + Unpin + 'static
{
    /// The owning module, e.g. `@base`.
    const CONFIG_PREFIX: &'static str;
    /// The setting's name inside the module, e.g. `site_metadata`.
    const CONFIG_KEY: &'static str;

    fn full_config_key() -> String {
        format!("{}/{}", Self::CONFIG_PREFIX, Self::CONFIG_KEY)
    }
}

/// Read the stored value of `T`, or `T::default()` when no row exists.
pub struct FindModuleConfig<T: ModuleConfig>(PhantomData<fn() -> T>);

impl<T: ModuleConfig> FindModuleConfig<T> {
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<T: ModuleConfig> Default for FindModuleConfig<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: ModuleConfig> Query for FindModuleConfig<T> {
    type Effect = Read<ModuleConfigEntity>;
}

impl<T: ModuleConfig> Execute<PgSource> for FindModuleConfig<T> {
    type Output = T;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let key = T::full_config_key();
        let stored = sqlx::query_scalar!(
            r#"SELECT "value" AS "value: Json<T>" FROM "base"."module_config" WHERE "key" = $1"#,
            key
        )
        .fetch_optional(conn)
        .await?;
        Ok(stored.map(|Json(value)| value).unwrap_or_default())
    }
}

/// Insert or replace the stored value of `T`, and record the change in the
/// audit log (`base.config.changed`, with the key) in the same statement.
/// The record names the actor when there is one, and not the value, which
/// may hold a secret.
pub struct UpsertModuleConfig<T: ModuleConfig> {
    pub value: T,
    /// Who changed it and with which credential; `None` for an operator's CLI.
    pub actor: Option<(rebac::Subject, Uuid)>,
}

impl<T: ModuleConfig> Query for UpsertModuleConfig<T> {
    type Effect = (Write<ModuleConfigEntity>, Write<AuditRecordEntity>);
}

impl<T: ModuleConfig> Execute<PgSource> for UpsertModuleConfig<T> {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let key = T::full_config_key();
        sqlx::query_file!(
            "sql/upsert_module_config.sql",
            key,
            Json(&self.value) as _,
            Uuid::now_v7(),
            self.actor.map(|(s, _)| s.id()),
            self.actor.map(|(s, _)| kind(s)),
            self.actor.map(|(_, c)| c),
        )
        .execute(conn)
        .await?;
        Ok(())
    }
}

/// Store `T::default()` unless a value of `T` is stored. Outputs whether it
/// stored one.
pub struct InsertDefaultModuleConfig<T: ModuleConfig>(PhantomData<fn() -> T>);

impl<T: ModuleConfig> InsertDefaultModuleConfig<T> {
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<T: ModuleConfig> Default for InsertDefaultModuleConfig<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: ModuleConfig> Query for InsertDefaultModuleConfig<T> {
    type Effect = Write<ModuleConfigEntity>;
}

impl<T: ModuleConfig> Execute<PgSource> for InsertDefaultModuleConfig<T> {
    type Output = bool;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let key = T::full_config_key();
        let value = T::default();
        let inserted = sqlx::query!(
            r#"
            INSERT INTO "base"."module_config" ("key", "value") VALUES ($1, $2)
            ON CONFLICT ("key") DO NOTHING
            "#,
            key,
            Json(&value) as _
        )
        .execute(conn)
        .await?;
        Ok(inserted.rows_affected() == 1)
    }
}
