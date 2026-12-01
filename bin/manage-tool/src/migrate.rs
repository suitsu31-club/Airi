//! `migrate`: the SQL migrations in `migrations/`, embedded at build time.

use crate::settings;
use anyhow::{Context, bail};
use clap::Subcommand;
use sqlx::PgPool;
use sqlx::migrate::{AppliedMigration, Migrate, Migrator};

static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(flatten)]
    database: settings::Database,
    #[command(subcommand)]
    action: Action,
}

#[derive(Debug, Subcommand)]
enum Action {
    /// Apply every pending migration.
    Up,
    /// Revert the latest applied migration, or with `--to` every applied
    /// migration after that version. Down migrations may lose data.
    Down {
        /// Keep this version and the ones before it (`0` reverts all).
        #[arg(long, value_name = "VERSION")]
        to: Option<i64>,
    },
    /// List the migrations and whether each is applied. Fails when the
    /// database disagrees with `migrations/`.
    Status,
}

pub async fn run(args: Args) -> anyhow::Result<()> {
    let pool = args.database.connect().await?;
    match args.action {
        Action::Up => {
            let before = applied(&pool).await?.versions();
            MIGRATOR.run(&pool).await.context("applying migrations")?;
            let after = applied(&pool).await?.versions();
            report(
                "applied",
                after.iter().filter(|version| !before.contains(version)),
            );
        }
        Action::Down { to } => {
            let before = applied(&pool).await?.versions();
            let target = match (to, before.as_slice()) {
                (Some(target), _) => target,
                (None, [] | [_]) => 0,
                (None, [.., previous, _]) => *previous,
            };
            MIGRATOR
                .undo(&pool, target)
                .await
                .context("reverting migrations")?;
            let after = applied(&pool).await?.versions();
            report(
                "reverted",
                before
                    .iter()
                    .rev()
                    .filter(|version| !after.contains(version)),
            );
        }
        Action::Status => status(&pool).await?,
    }
    Ok(())
}

/// What the migrations table records.
struct Applied {
    migrations: Vec<AppliedMigration>,
    /// The version that failed partway, if any.
    dirty: Option<i64>,
}

impl Applied {
    fn versions(&self) -> Vec<i64> {
        self.migrations.iter().map(|m| m.version).collect()
    }
}

/// Creates the migrations table on a fresh database, as `run` and `undo` do.
async fn applied(pool: &PgPool) -> anyhow::Result<Applied> {
    let table = MIGRATOR.table_name.as_ref();
    let mut conn = pool.acquire().await.context("connecting to PostgreSQL")?;
    conn.ensure_migrations_table(table)
        .await
        .context("creating the migrations table")?;
    let dirty = conn
        .dirty_version(table)
        .await
        .context("reading the migrations table")?;
    let migrations = conn
        .list_applied_migrations(table)
        .await
        .context("reading the migrations table")?;
    Ok(Applied { migrations, dirty })
}

fn report<'a>(verb: &str, versions: impl Iterator<Item = &'a i64>) {
    let mut changed = false;
    for &version in versions {
        changed = true;
        println!("{verb} {version:04} {}", describe(version));
    }
    if !changed {
        println!("nothing to do");
    }
}

fn describe(version: i64) -> &'static str {
    MIGRATOR
        .iter()
        .find(|migration| migration.version == version)
        .map_or("(not in migrations/)", |migration| {
            migration.description.as_ref()
        })
}

async fn status(pool: &PgPool) -> anyhow::Result<()> {
    let Applied { migrations, dirty } = applied(pool).await?;
    let mut healthy = true;

    for migration in MIGRATOR
        .iter()
        .filter(|migration| !migration.migration_type.is_down_migration())
    {
        let recorded = migrations.iter().find(|m| m.version == migration.version);
        let state = match recorded {
            None => "pending",
            Some(recorded) if recorded.checksum != migration.checksum => {
                healthy = false;
                "CHANGED after it was applied"
            }
            Some(_) => "applied",
        };
        println!(
            "{:04} {:<32} {state}",
            migration.version, migration.description
        );
    }
    for recorded in migrations
        .iter()
        .filter(|m| !MIGRATOR.version_exists(m.version))
    {
        healthy = false;
        println!(
            "{:04} {:<32} applied, but MISSING from migrations/",
            recorded.version, "?"
        );
    }
    if let Some(version) = dirty {
        healthy = false;
        println!(
            "{version:04} FAILED partway: repair the database by hand, then delete its row \
             from {}",
            MIGRATOR.table_name
        );
    }

    if !healthy {
        bail!("the database disagrees with migrations/");
    }
    Ok(())
}
