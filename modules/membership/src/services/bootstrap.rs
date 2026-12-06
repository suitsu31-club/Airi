//! `BootstrapService`: the first administrator of a fresh deployment
//! (`manage-tool admin create`).
//!
//! Only a member can let anyone in, so a fresh deployment needs one created
//! from outside the request path. [`CreateAdministrator`] creates an
//! `invited` member holding root, which `auth` issues an enrolment link for:
//! the [`Bootstrapped`] proof it returns is what lets `auth` do so without a
//! caller. While a member that is `invited` or `active` holds root, it
//! refuses unless forced.
//!
//! The member has no invitation, so the purge of unenrolled members deletes
//! it, with its grant, once it has stayed `invited` for `enrolment_hours`
//! ([`InvitationConfig`]); creating another is then no longer refused.

use crate::config::InvitationConfig;
use crate::entities::db::grant::{InsertOrganizationGrant, OrganizationRoleGrantEntity};
use crate::entities::db::lock::{AdvisoryXactLock, ROOT_HOLDERS_LOCK};
use crate::entities::db::member::{InsertMember, MemberEntity, MemberId, MemberState};
use crate::entities::db::role::{RoleId, RoleKind};
use crate::entities::db::root_holders::PresentRootHolders;
use crate::entities::db::subject::{InsertSubject, SubjectEntity, SubjectId, SubjectKind};
use crate::events::grant::{GrantAdded, GrantHolder};
use crate::events::member::MemberCreated;
use crate::services::authz_cache::{AuthzReport, MembershipDb, committed};
use crate::services::member::{conflict_is_invalid, try_run};
use crate::utils::text::{ValidDisplayName, ValidUsername};
use crate::utils::time::utc;
use anyhow::anyhow;
use base::Error;
use base::services::config::{ConfigLoader, LoadConfig};
use kanau::processor::Processor;
use rebac::Subject;
use sqlx::Postgres;
use std::convert::Infallible;
use std::time::{Duration, SystemTime};
use time::PrimitiveDateTime;
use uuid::Uuid;
use wakuwaku::entity::sqlx::transaction::{Either, Transaction, Tx, TxEnd, TxFlow, TxState};
use wakuwaku::entity::tx_effect;
use wakuwaku::iggy::Publisher;
use wakuwaku::proof::{Proven, PureVerifier, ValidateError};

/// Creates first administrators. Unguarded: only `manage-tool` builds it.
#[derive(Clone)]
pub struct BootstrapService {
    db: MembershipDb,
    publisher: Publisher,
    config: ConfigLoader,
}

impl BootstrapService {
    /// `config` gives `enrolment_hours`.
    pub const fn new(db: MembershipDb, publisher: Publisher, config: ConfigLoader) -> Self {
        Self {
            db,
            publisher,
            config,
        }
    }
}

/// Create an `invited` member named `username` that holds root. Refused
/// with [`BootstrapError::RootHeld`] while a member that is `invited` or
/// `active` holds root, unless `force`; `InvalidInput` if the username is
/// taken.
#[derive(Debug)]
pub struct CreateAdministrator {
    /// Fixed: the member enrols with it.
    pub username: Proven<String, ValidUsername>,
    /// `None` lets the member pick one while enrolling.
    pub display_name: Option<Proven<String, ValidDisplayName>>,
    /// Create one even while another member holds root.
    pub force: bool,
}

/// Evidence that a member is an administrator [`CreateAdministrator`] just
/// created. Only this module mints it.
#[derive(Debug)]
pub struct Bootstrapped(());

fn bootstrapped(_: &MemberId) -> Result<Bootstrapped, ValidateError<Infallible>> {
    Ok(Bootstrapped(()))
}

static BOOTSTRAPPED: PureVerifier<MemberId, Bootstrapped> = PureVerifier::new(bootstrapped);

/// A created administrator.
#[derive(Debug)]
pub struct CreatedAdministrator {
    pub member: Proven<MemberId, Bootstrapped>,
    /// When the purge deletes the member unless it has enrolled (UTC).
    pub enrol_before: PrimitiveDateTime,
}

/// Why [`CreateAdministrator`] created nobody.
#[derive(Debug, thiserror::Error)]
pub enum BootstrapError {
    /// This many members that are `invited` or `active` hold root.
    #[error("{0} member(s) already hold root")]
    RootHeld(i64),
    #[error(transparent)]
    Failed(#[from] Error),
}

impl From<wakuwaku::iggy::error::Error> for BootstrapError {
    fn from(error: wakuwaku::iggy::error::Error) -> Self {
        Self::Failed(error.into())
    }
}

impl Processor<CreateAdministrator> for BootstrapService {
    type Output = CreatedAdministrator;
    type Error = BootstrapError;

    #[tracing::instrument(skip_all, err)]
    async fn process(
        &self,
        input: CreateAdministrator,
    ) -> Result<CreatedAdministrator, BootstrapError> {
        let config = self
            .config
            .process(LoadConfig::<InvitationConfig>::new())
            .await?;
        let enrol_before = SystemTime::now()
            .checked_add(Duration::from_secs(
                u64::from(config.enrolment_hours).saturating_mul(3600),
            ))
            .and_then(utc)
            .ok_or_else(|| Error::Io(anyhow!("the enrolment deadline is out of range")))?;
        let member = MemberId::generate();
        let grant = Uuid::now_v7();
        let new = NewAdministrator {
            member,
            grant,
            username: input.username.subject().clone(),
            display_name: input.display_name.map(|name| name.subject().clone()),
            force: input.force,
        };
        match committed(
            self.db
                .process(Transaction(BootstrapFlow::Start(new)))
                .await,
        )? {
            Outcome::Created => {}
            Outcome::RootHeld(holders) => return Err(BootstrapError::RootHeld(holders)),
        }
        self.publisher
            .publish(MemberCreated {
                member_id: member.0,
                invited: true,
            })
            .await?;
        self.publisher
            .publish(GrantAdded {
                grant_id: grant,
                role_id: RoleId::ROOT.0,
                holder: GrantHolder::Subject(Subject::Member(member.0).into()),
                valid_from_ms: None,
                valid_until_ms: None,
            })
            .await?;
        let member = BOOTSTRAPPED
            .prove(member)
            .map_err(|denied| Error::BusinessPanic(anyhow::Error::new(denied)))?;
        Ok(CreatedAdministrator {
            member,
            enrol_before,
        })
    }
}

struct NewAdministrator {
    member: MemberId,
    grant: Uuid,
    username: String,
    display_name: Option<String>,
    force: bool,
}

/// What [`BootstrapFlow`] did: a refusal commits, having written nothing.
enum Outcome {
    Created,
    RootHeld(i64),
}

enum BootstrapFlow {
    Start(NewAdministrator),
    End(TxEnd<BootstrapFlow>),
}

tx_effect! {
    enum BootstrapEffect {
        write SubjectEntity,
        write MemberEntity,
        write OrganizationRoleGrantEntity,
    }
}

impl From<TxEnd<BootstrapFlow>> for BootstrapFlow {
    fn from(end: TxEnd<BootstrapFlow>) -> Self {
        Self::End(end)
    }
}

impl TxFlow for BootstrapFlow {
    type Capability = BootstrapEffect;
    type Database = Postgres;
    type Commit = Outcome;
    type Abort = Error;
    type Report = AuthzReport;

    async fn step(mut tx: Tx<'_, Self>, state: Self) -> TxState<'_, Self> {
        let new = match state {
            Self::Start(new) => new,
            end @ Self::End(_) => return tx.end(end).await,
        };
        try_run!(tx, AdvisoryXactLock(ROOT_HOLDERS_LOCK));
        if !new.force {
            let holders = try_run!(tx, PresentRootHolders);
            if holders > 0 {
                return tx
                    .end(Self::End(TxEnd::Commit {
                        output: Outcome::RootHeld(holders),
                        report: AuthzReport::default(),
                    }))
                    .await;
            }
        }
        let subject = SubjectId(new.member.0);
        try_run!(
            tx,
            InsertSubject {
                id: subject,
                kind: SubjectKind::Member,
            }
        );
        try_run!(
            tx,
            InsertMember {
                id: new.member,
                state: MemberState::Invited,
                username: Some(new.username),
                display_name: new.display_name,
                locale: None,
            },
            conflict_is_invalid
        );
        try_run!(
            tx,
            InsertOrganizationGrant {
                id: new.grant,
                role: RoleId::ROOT,
                role_kind: RoleKind::Root,
                subject_id: Some(subject),
                subject_kind: Some(SubjectKind::Member),
                group_id: None,
                valid_from: None,
                valid_until: None,
            }
        );
        tx.end(Self::End(TxEnd::Commit {
            output: Outcome::Created,
            report: AuthzReport::subject(subject),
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
