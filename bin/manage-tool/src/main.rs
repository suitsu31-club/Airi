//! # `manage-tool`
//!
//! Command-line administration tool for the application. It prepares a
//! deployment before `app-server` starts and changes it outside the request
//! path:
//!
//! - `migrate up | down | status`: the SQL migrations in `migrations/`,
//! - `config seed | get | set`: module configuration in `base.module_config`,
//! - `iggy provision`: the Iggy stream and every module's topics,
//! - `permissions sync`: the permission names modules declare in code,
//! - `admin create`: the first administrator, with a link to enrol.
//!
//! Every command but `admin create` is idempotent; every command exits
//! non-zero on failure. The modules it manages are listed in [`modules`].
//!
//! See `bin/manage-tool/README.md` for the full description.

#![deny(clippy::unwrap_used)]
#![deny(clippy::expect_used)]
#![deny(clippy::panic)]
#![warn(clippy::arithmetic_side_effects)]

mod admin;
mod config;
mod iggy;
mod migrate;
mod modules;
mod permissions;
mod settings;

use clap::{Parser, Subcommand};
use std::process::ExitCode;

#[derive(Debug, Parser)]
#[command(version, about = "Prepares and administers an Airi deployment")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Apply, revert or inspect the SQL migrations.
    Migrate(migrate::Args),
    /// Seed, read and change module configuration.
    Config(config::Args),
    /// Create the Iggy stream and topics.
    Iggy(iggy::Args),
    /// Mirror the permissions modules declare in the database.
    Permissions(permissions::Args),
    /// Create the first administrator of a fresh deployment.
    Admin(admin::Args),
}

#[tokio::main]
async fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Migrate(args) => migrate::run(args).await,
        Command::Config(args) => config::run(args).await,
        Command::Iggy(args) => iggy::run(args).await,
        Command::Permissions(args) => permissions::run(args).await,
        Command::Admin(args) => admin::run(args).await,
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}
