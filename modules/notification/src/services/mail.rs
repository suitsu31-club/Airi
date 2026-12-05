//! `MailAdminService`: mail administration for the console, over `mailer`'s
//! sender management and the notice sender in [`EmailConfig`].
//!
//! The notice sender is kept usable: it can't be set to an unknown or
//! disabled sender, renamed away from, or disabled.

use crate::config::EmailConfig;
use crate::permissions::{ReadMail, WriteMail};
use base::Error;
use base::services::config::{ConfigLoader, ConfigUpdater, LoadConfig, UpdateConfig};
use kanau::processor::Processor;
use mailer::services::delivery::{MailDeliveryService, RelayAnswer, TestTransport};
use mailer::services::mailer::{ActiveSender, MailerService};
use mailer::services::manage::{
    CreateSender, FindSender, GetTransport, ListSenders, MailerManageService, MailerMode,
    SenderSettings, SenderView, SetSenderEnabled, SetSenderLogin, SetTransportMode, SmtpLogin,
    SmtpSenderId, TransportView, UpdateSender, ValidSenderSettings, ValidSmtpLogin,
};
use membership::services::access::{Allowed, Guard};
use rebac::Organization;
use type_safe_data::mail::EmailAddress;
use wakuwaku::proof::{CheckOrder, Proven, ValidateError, prove};

/// Proof the caller may read the mail settings.
pub type ReadMailGuard = Guard<Organization, Allowed<ReadMail, Organization>>;
/// Proof the caller may change the mail settings.
pub type WriteMailGuard = Guard<Organization, Allowed<WriteMail, Organization>>;

/// Mail administration.
#[derive(Clone)]
pub struct MailAdminService {
    manage: MailerManageService,
    mailer: MailerService,
    delivery: MailDeliveryService,
    config: ConfigLoader,
    updater: ConfigUpdater,
}

impl MailAdminService {
    pub const fn new(
        manage: MailerManageService,
        mailer: MailerService,
        delivery: MailDeliveryService,
        config: ConfigLoader,
        updater: ConfigUpdater,
    ) -> Self {
        Self {
            manage,
            mailer,
            delivery,
            config,
            updater,
        }
    }

    async fn notice_sender(&self) -> Result<Option<String>, Error> {
        Ok(self
            .config
            .process(LoadConfig::<EmailConfig>::new())
            .await?
            .sender)
    }
}

/// The transport and the notice sender.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailSettingsView {
    pub transport: TransportView,
    /// The name of the sender notices go out as.
    pub notice_sender: Option<String>,
}

/// A sender, and whether notices go out as it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailSenderView {
    pub sender: SenderView,
    pub sends_notices: bool,
}

/// The mail settings.
#[derive(Debug)]
pub struct GetMailSettings {
    pub guard: ReadMailGuard,
}

impl Processor<GetMailSettings> for MailAdminService {
    type Output = MailSettingsView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: GetMailSettings) -> Result<MailSettingsView, Error> {
        Ok(MailSettingsView {
            transport: self.manage.process(GetTransport).await?,
            notice_sender: self.notice_sender().await?,
        })
    }
}

/// Replace the transport mode and the notice sender. Fails with
/// `InvalidInput` for a notice sender that is unknown or disabled.
#[derive(Debug)]
pub struct UpdateMailSettings {
    pub guard: WriteMailGuard,
    pub mode: MailerMode,
    pub notice_sender: Option<String>,
}

impl Processor<UpdateMailSettings> for MailAdminService {
    type Output = MailSettingsView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: UpdateMailSettings) -> Result<MailSettingsView, Error> {
        if let Some(name) = &input.notice_sender {
            match prove::<_, ActiveSender>(name.clone(), &self.mailer, CheckOrder::Sequential).await
            {
                Ok(_) => {}
                Err(ValidateError::Deny(_)) => return Err(Error::InvalidInput),
                Err(ValidateError::IoError(error)) => return Err(error),
            }
        }
        let by = Some(input.guard.subject().caller.clone());
        let transport = self
            .manage
            .process(SetTransportMode {
                mode: input.mode,
                by: by.clone(),
            })
            .await?;
        self.updater
            .process(UpdateConfig {
                value: EmailConfig {
                    sender: input.notice_sender.clone(),
                },
                by,
            })
            .await?;
        Ok(MailSettingsView {
            transport,
            notice_sender: input.notice_sender,
        })
    }
}

/// Every sender, by name.
#[derive(Debug)]
pub struct ListMailSenders {
    pub guard: ReadMailGuard,
}

impl Processor<ListMailSenders> for MailAdminService {
    type Output = Vec<MailSenderView>;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, _: ListMailSenders) -> Result<Vec<MailSenderView>, Error> {
        let notice = self.notice_sender().await?;
        Ok(self
            .manage
            .process(ListSenders)
            .await?
            .into_iter()
            .map(|sender| MailSenderView {
                sends_notices: Some(&sender.name) == notice.as_ref(),
                sender,
            })
            .collect())
    }
}

/// Add a sender. Fails with `InvalidInput` if its name is taken.
#[derive(Debug)]
pub struct CreateMailSender {
    pub guard: WriteMailGuard,
    pub settings: Proven<SenderSettings, ValidSenderSettings>,
    pub login: Option<Proven<SmtpLogin, ValidSmtpLogin>>,
    pub enabled: bool,
}

impl Processor<CreateMailSender> for MailAdminService {
    type Output = MailSenderView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: CreateMailSender) -> Result<MailSenderView, Error> {
        let sender = self
            .manage
            .process(CreateSender {
                settings: input.settings,
                login: input.login,
                enabled: input.enabled,
            })
            .await?;
        self.view(sender).await
    }
}

/// Replace a sender's settings; its login and enabled flag stay. Fails with
/// `NotFound` for an unknown sender, and with `InvalidInput` for a taken
/// name or renaming the notice sender.
#[derive(Debug)]
pub struct UpdateMailSender {
    pub guard: WriteMailGuard,
    pub id: SmtpSenderId,
    pub settings: Proven<SenderSettings, ValidSenderSettings>,
}

impl Processor<UpdateMailSender> for MailAdminService {
    type Output = MailSenderView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: UpdateMailSender) -> Result<MailSenderView, Error> {
        let current = self.manage.process(FindSender { id: input.id }).await?;
        let notice = self.notice_sender().await?;
        if notice.as_ref() == Some(&current.name) && input.settings.subject().name != current.name {
            return Err(Error::InvalidInput);
        }
        let sender = self
            .manage
            .process(UpdateSender {
                id: input.id,
                settings: input.settings,
            })
            .await?;
        Ok(MailSenderView {
            sends_notices: notice.as_ref() == Some(&sender.name),
            sender,
        })
    }
}

/// Enable or disable a sender. Fails with `NotFound` for an unknown sender,
/// and with `InvalidInput` for disabling the notice sender.
#[derive(Debug)]
pub struct SetMailSenderEnabled {
    pub guard: WriteMailGuard,
    pub id: SmtpSenderId,
    pub enabled: bool,
}

impl Processor<SetMailSenderEnabled> for MailAdminService {
    type Output = MailSenderView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: SetMailSenderEnabled) -> Result<MailSenderView, Error> {
        let notice = self.notice_sender().await?;
        if !input.enabled {
            let current = self.manage.process(FindSender { id: input.id }).await?;
            if notice.as_ref() == Some(&current.name) {
                return Err(Error::InvalidInput);
            }
        }
        let sender = self
            .manage
            .process(SetSenderEnabled {
                id: input.id,
                enabled: input.enabled,
            })
            .await?;
        Ok(MailSenderView {
            sends_notices: notice.as_ref() == Some(&sender.name),
            sender,
        })
    }
}

/// Replace a sender's login, or remove it with `None`. Fails with
/// `NotFound` for an unknown sender.
#[derive(Debug)]
pub struct SetMailSenderLogin {
    pub guard: WriteMailGuard,
    pub id: SmtpSenderId,
    pub login: Option<Proven<SmtpLogin, ValidSmtpLogin>>,
}

impl Processor<SetMailSenderLogin> for MailAdminService {
    type Output = MailSenderView;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: SetMailSenderLogin) -> Result<MailSenderView, Error> {
        self.manage
            .process(SetSenderLogin {
                id: input.id,
                login: input.login,
            })
            .await?;
        let sender = self.manage.process(FindSender { id: input.id }).await?;
        self.view(sender).await
    }
}

/// One plain-text message through a sender now, whatever the mode and its
/// enabled flag. Fails with `NotFound` for an unknown sender.
#[derive(Debug)]
pub struct SendTestEmail {
    pub guard: WriteMailGuard,
    pub sender_id: SmtpSenderId,
    pub to: EmailAddress,
}

impl Processor<SendTestEmail> for MailAdminService {
    type Output = RelayAnswer;
    type Error = Error;

    #[tracing::instrument(skip_all, err)]
    async fn process(&self, input: SendTestEmail) -> Result<RelayAnswer, Error> {
        self.delivery
            .process(TestTransport {
                sender_id: input.sender_id,
                send_to: input.to,
            })
            .await
    }
}

impl MailAdminService {
    async fn view(&self, sender: SenderView) -> Result<MailSenderView, Error> {
        let notice = self.notice_sender().await?;
        Ok(MailSenderView {
            sends_notices: notice.as_ref() == Some(&sender.name),
            sender,
        })
    }
}
