//! `PortalService`: what a signed-in member sees of the applications: the
//! ones it may launch, and its consents. Every call acts on the caller's
//! own data.

use crate::entities::db::application::{
    ApplicationEntity, ApplicationId, ListApplications as ListApplicationRows,
};
use crate::entities::db::consent::{ConsentRow, ConsentsOf, DeleteConsent};
use crate::events::audit::CONSENT_REVOKED;
use crate::services::application_resource;
use base::Error;
use base::events::audit::AuditRecord;
use kanau::processor::Processor;
use membership::services::access::{Guard, MemberObject};
use membership::services::access_rule::{AccessDecision, CheckAccess, ResourceAccessService};
use membership::services::resolver::PermissionResolver;
use rebac::{IsSelf, Subject};
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;

/// The caller is the member it acts on.
pub type OwnGuard = Guard<MemberObject, IsSelf<PermissionResolver>>;

/// The member's view of the applications.
#[derive(Clone)]
pub struct PortalService {
    db: Db<PgSource, ReadWrite>,
    access: ResourceAccessService,
    publisher: Publisher,
}

impl PortalService {
    pub const fn new(
        db: Db<PgSource, ReadWrite>,
        access: ResourceAccessService,
        publisher: Publisher,
    ) -> Self {
        Self {
            db,
            access,
            publisher,
        }
    }
}

/// The applications whose access rule admits the member now, oldest first.
pub struct ListLaunchableApplications {
    pub guard: OwnGuard,
}

/// The member's consents, most recently granted first.
pub struct ListConsents {
    pub guard: OwnGuard,
}

/// Forget the member's consent to `application`: its next sign-in asks
/// again. `NotFound` if there is none.
pub struct RevokeConsent {
    pub guard: OwnGuard,
    pub application: ApplicationId,
}

impl Processor<ListLaunchableApplications> for PortalService {
    type Output = Vec<ApplicationEntity>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(
        &self,
        input: ListLaunchableApplications,
    ) -> Result<Vec<ApplicationEntity>, Error> {
        let member = input.guard.subject().object.0;
        let applications = self.db.process(ListApplicationRows).await?;
        let mut launchable = Vec::with_capacity(applications.len());
        for application in applications {
            let decision = self
                .access
                .process(CheckAccess {
                    member,
                    resource: application_resource(application.id),
                })
                .await?;
            if let AccessDecision::Allow(_) = decision {
                launchable.push(application);
            }
        }
        Ok(launchable)
    }
}

impl Processor<ListConsents> for PortalService {
    type Output = Vec<ConsentRow>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ListConsents) -> Result<Vec<ConsentRow>, Error> {
        let member_id = input.guard.subject().object.0;
        Ok(self.db.process(ConsentsOf { member_id }).await?)
    }
}

impl Processor<RevokeConsent> for PortalService {
    type Output = ();
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: RevokeConsent) -> Result<(), Error> {
        let action = input.guard.subject();
        let member = action.object.0;
        let deleted = self
            .db
            .process(DeleteConsent {
                member_id: member,
                application_id: input.application,
            })
            .await?;
        if !deleted {
            return Err(Error::NotFound);
        }
        AuditRecord::new(CONSENT_REVOKED)
            .caller(&action.caller)
            .subject(Subject::Member(member.0))
            .detail("application_id", input.application.0.to_string())
            .publish(&self.publisher)
            .await?;
        Ok(())
    }
}
