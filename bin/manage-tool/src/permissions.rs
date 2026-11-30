//! `permissions`: the permission names modules declare in code, mirrored in
//! `membership.permission`.

use crate::modules;
use crate::settings;
use anyhow::Context;
use clap::Subcommand;
use kanau::processor::Processor;
use membership::services::authz_cache::membership_db;
use membership::services::permission_sync::{PermissionSyncService, SyncPermissions};
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(flatten)]
    database: settings::Database,
    #[command(flatten)]
    redis: settings::Redis,
    #[command(subcommand)]
    action: Action,
}

#[derive(Debug, Subcommand)]
enum Action {
    /// Store every declared permission, delete the ones no module declares
    /// any more, and reset the permissions of the built-in roles
    /// `identity_admin` and `group_maintainer` to their declared defaults.
    /// Drops every cached permission set.
    Sync,
}

pub async fn run(args: Args) -> anyhow::Result<()> {
    let pool = args.database.connect().await?;
    let redis = args.redis.connect().await?;
    match args.action {
        Action::Sync => {
            let sync = PermissionSyncService::new(membership_db(
                Db::<PgSource, ReadWrite>::new(PgSource::new(pool)),
                redis,
            ));
            let report = sync
                .process(SyncPermissions {
                    specs: modules::permissions().copied().collect(),
                })
                .await
                .context("syncing permissions")?;
            println!(
                "permissions: upserted {}, deleted {}",
                report.upserted, report.deleted
            );
        }
    }
    Ok(())
}
