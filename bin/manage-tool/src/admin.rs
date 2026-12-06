//! `admin`: the first administrator of a fresh deployment.

use crate::settings;
use anyhow::{Context, anyhow};
use auth::services::session::SessionService;
use auth::services::sign_in::{IssueAdministratorEnrolmentLink, SignInService};
use base::Error;
use base::services::config::ConfigLoader;
use clap::Subcommand;
use kanau::processor::Processor;
use membership::services::authz_cache::membership_db;
use membership::services::bootstrap::{BootstrapError, BootstrapService, CreateAdministrator};
use membership::services::query::MembershipQueryService;
use membership::services::resolver::PermissionResolver;
use membership::utils::text::{VALID_DISPLAY_NAME, VALID_USERNAME};
use time::format_description::well_known::Rfc3339;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadOnly, ReadWrite};

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(flatten)]
    database: settings::Database,
    #[command(flatten)]
    redis: settings::Redis,
    #[command(flatten)]
    iggy: settings::Iggy,
    #[command(subcommand)]
    action: Action,
}

#[derive(Debug, Subcommand)]
enum Action {
    /// Create a member holding root and print a one-time link to enrol its
    /// first credential. Refused while an invited or active member holds
    /// root, unless `--force`.
    Create {
        /// The member's username, fixed for enrolment: lowercase letters
        /// and digits, single hyphens between them, up to 39 characters.
        #[arg(long)]
        username: String,
        /// The display name; left out, the member picks one while
        /// enrolling.
        #[arg(long)]
        display_name: Option<String>,
        /// Create one even while another member holds root.
        #[arg(long)]
        force: bool,
    },
}

pub async fn run(args: Args) -> anyhow::Result<()> {
    match args.action {
        Action::Create {
            username,
            display_name,
            force,
        } => {
            let input = CreateAdministrator {
                username: VALID_USERNAME
                    .prove(username.clone())
                    .context("invalid --username")?,
                display_name: display_name
                    .map(|name| VALID_DISPLAY_NAME.prove(name))
                    .transpose()
                    .context("invalid --display-name")?,
                force,
            };
            let pool = args.database.connect().await?;
            let redis = args.redis.connect().await?;
            let publisher = args.iggy.publisher().await?;
            let read = Db::<PgSource, ReadOnly>::new(PgSource::new(pool.clone()));
            let write = Db::<PgSource, ReadWrite>::new(PgSource::new(pool));
            let config = ConfigLoader::new(read.clone(), redis.clone());

            let created = BootstrapService::new(
                membership_db(write.clone(), redis.clone()),
                publisher.clone(),
                config.clone(),
            )
            .process(input)
            .await
            .map_err(|error| match error {
                BootstrapError::RootHeld(holders) => anyhow!(
                    "{holders} invited or active member(s) already hold root; sign in as one, \
                     or pass --force to create another administrator"
                ),
                BootstrapError::Failed(Error::InvalidInput) => {
                    anyhow!("the username {username} is taken")
                }
                BootstrapError::Failed(error) => {
                    anyhow::Error::new(error).context("creating the administrator")
                }
            })?;
            let member = created.member.subject().0;

            let sessions =
                SessionService::new(write, redis.clone(), publisher.clone(), config.clone());
            let sign_in = SignInService::new(
                redis.clone(),
                publisher,
                config,
                sessions,
                MembershipQueryService::new(read.clone()),
                PermissionResolver::new(read, redis),
            );
            let issued = sign_in
                .process(IssueAdministratorEnrolmentLink {
                    member: created.member,
                })
                .await
                .context("issuing the enrolment link")?;

            // The link stops working at its own expiry, or when the purge
            // deletes the member that never enrolled, whichever comes first.
            let until = issued.expires_at.min(created.enrol_before).assume_utc();
            let until = until.replace_nanosecond(0).unwrap_or(until);
            println!("created administrator {username} (member {member}), holding root");
            println!(
                "enrolment link, for one use until {}:",
                until.format(&Rfc3339)?
            );
            println!("{}", issued.link);
        }
    }
    Ok(())
}
