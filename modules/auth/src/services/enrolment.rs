//! `EnrolmentService`: activating the invited member an enrolment flow
//! ([`StartEnrolment`](crate::services::sign_in::StartEnrolment)) enrolled
//! a first credential for. The passkey, password and upstream services
//! call it once the credential exists, and remove the credential again
//! when it fails, so the member stays invited and can try again.

use crate::entities::redis::sign_in::PendingEnrolment;
use base::Error;
use kanau::processor::Processor;
use membership::services::member::{ActivateMember, MemberId, MemberService, MemberState};
use membership::services::query::{FindRecipient, MembershipQueryService, RecipientState};
use membership::utils::text::{VALID_DISPLAY_NAME, VALID_USERNAME};
use rebac::Subject;
use wakuwaku::proof::{Proven, PureVerifier, ValidateError};

/// Activates the invited member an enrolment flow enrolled a credential
/// for.
#[derive(Clone)]
pub struct EnrolmentService {
    membership: MembershipQueryService,
    members: MemberService,
}

impl EnrolmentService {
    pub const fn new(membership: MembershipQueryService, members: MemberService) -> Self {
        Self {
            membership,
            members,
        }
    }
}

/// Make `enrolment`'s member active with its names. `fallback_display_name`
/// (e.g. the name at an upstream provider) is used when neither the visitor
/// nor the invitation set one; then the username. `InvalidInput` when the
/// member is neither invited nor active, or `ActivateMember` refuses the
/// names (the username is taken); `NotFound` for an unknown member.
#[derive(Debug)]
pub struct ActivateEnrolment {
    pub enrolment: PendingEnrolment,
    pub fallback_display_name: Option<String>,
}

/// What [`ActivateEnrolment`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activation {
    Activated,
    /// The member was active already: an enrolment tried again after its
    /// activation went through.
    AlreadyActive,
}

/// `text` proven by `verifier`; a denial is `InvalidInput`.
fn proven<P>(
    verifier: &PureVerifier<String, P, str>,
    text: String,
) -> Result<Proven<String, P>, Error> {
    verifier.prove(text).map_err(|error| match error {
        ValidateError::Deny(_) => Error::InvalidInput,
        ValidateError::IoError(never) => match never {},
    })
}

impl Processor<ActivateEnrolment> for EnrolmentService {
    type Output = Activation;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: ActivateEnrolment) -> Result<Activation, Error> {
        let enrolment = input.enrolment;
        let member = MemberId(enrolment.member);
        let recipient = self
            .membership
            .process(FindRecipient {
                subject: Subject::Member(member.0),
            })
            .await?
            .ok_or(Error::NotFound)?;
        match recipient.state {
            RecipientState::Member(MemberState::Invited) => {}
            RecipientState::Member(MemberState::Active) => return Ok(Activation::AlreadyActive),
            _ => return Err(Error::InvalidInput),
        }
        let username = enrolment
            .username
            .clone()
            .map(|name| proven(&VALID_USERNAME, name))
            .transpose()?;
        let display_name = match (&enrolment.display_name, &enrolment.invitation_display_name) {
            (Some(picked), _) => Some(proven(&VALID_DISPLAY_NAME, picked.clone())?),
            // `ActivateMember` keeps the invitation's.
            (None, Some(_)) => None,
            // Neither picked nor set: the fallback, else the username.
            (None, None) => input
                .fallback_display_name
                .and_then(|name| VALID_DISPLAY_NAME.prove(name).ok())
                .or_else(|| {
                    enrolment
                        .username()
                        .and_then(|name| VALID_DISPLAY_NAME.prove(name.to_owned()).ok())
                }),
        };
        self.members
            .process(ActivateMember {
                member,
                username,
                display_name,
            })
            .await?;
        Ok(Activation::Activated)
    }
}
