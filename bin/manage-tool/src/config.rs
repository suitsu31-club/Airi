//! `config`: module configuration in `base.module_config`.

use crate::modules;
use crate::settings;
use anyhow::Context;
use base::services::config::{ConfigEntry, ConfigUpdater};
use clap::Subcommand;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(flatten)]
    database: settings::Database,
    #[command(subcommand)]
    action: Action,
}

#[derive(Debug, Subcommand)]
enum Action {
    /// Store the default of every setting that has no stored value.
    Seed,
    /// Print one setting as JSON: its stored value, or its default while none
    /// is stored.
    Get {
        /// The setting, e.g. `@mailer/transport`.
        key: String,
    },
    /// Replace one setting with a JSON value that decodes as its type, and
    /// drop its cached copy so every replica reloads it.
    Set {
        /// The setting, e.g. `@mailer/transport`.
        key: String,
        /// The whole new value, e.g. `{"mode":"smtp"}`.
        json: String,
        #[command(flatten)]
        redis: settings::Redis,
    },
}

pub async fn run(args: Args) -> anyhow::Result<()> {
    let pool = args.database.connect().await?;
    match args.action {
        Action::Seed => {
            let pg = Db::<PgSource, ReadWrite>::new(PgSource::new(pool));
            for entry in modules::configs() {
                let key = entry.full_key();
                let seeded = entry
                    .seed(&pg)
                    .await
                    .with_context(|| format!("seeding {key}"))?;
                println!("{key}: {}", if seeded { "seeded" } else { "already set" });
            }
        }
        Action::Get { key } => {
            let entry = find(&key)?;
            let pg = Db::<PgSource, ReadOnly>::new(PgSource::new(pool));
            let value = entry
                .get(&pg)
                .await
                .with_context(|| format!("reading {key}"))?;
            println!("{}", serde_json::to_string_pretty(&value)?);
        }
        Action::Set { key, json, redis } => {
            let entry = find(&key)?;
            let updater = ConfigUpdater::new(
                Db::<PgSource, ReadWrite>::new(PgSource::new(pool)),
                redis.connect().await?,
            );
            entry
                .set(&updater, &json)
                .await
                .with_context(|| format!("setting {key}"))?;
            println!("{key}: updated");
        }
    }
    Ok(())
}

fn find(key: &str) -> anyhow::Result<&'static ConfigEntry> {
    modules::configs()
        .find(|entry| entry.full_key() == key)
        .with_context(|| {
            let known: Vec<String> = modules::configs().map(ConfigEntry::full_key).collect();
            format!("unknown config key {key}; known keys: {}", known.join(", "))
        })
}
