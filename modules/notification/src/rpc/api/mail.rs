//! `app.notification.api.MailService`.

use super::convert;
use crate::permissions::{ReadMail, WriteMail};
use crate::services::mail::{
    CreateMailSender, GetMailSettings, ListMailSenders, MailAdminService, ReadMailGuard,
    SendTestEmail, SetMailSenderEnabled, SetMailSenderLogin, UpdateMailSender, UpdateMailSettings,
    WriteMailGuard,
};
use app_protobuf::notification::api as pb;
use app_protobuf::notification::api::mail_service_server::MailService as MailApi;
use base::Error;
use base::rpc::guard;
use kanau::processor::Processor;
use membership::services::access::Allowed;
use membership::services::resolver::PermissionResolver;
use rebac::{Caller, Organization};
use tonic::{Request, Response, Status};

/// Mail administration over gRPC.
#[derive(Clone)]
pub struct MailRpc {
    mail: MailAdminService,
    resolver: PermissionResolver,
}

impl MailRpc {
    pub const fn new(mail: MailAdminService, resolver: PermissionResolver) -> Self {
        Self { mail, resolver }
    }

    async fn read(&self, caller: Caller) -> Result<ReadMailGuard, Error> {
        guard::<_, Allowed<ReadMail, Organization>>(&self.resolver, caller, Organization).await
    }

    async fn write(&self, caller: Caller) -> Result<WriteMailGuard, Error> {
        guard::<_, Allowed<WriteMail, Organization>>(&self.resolver, caller, Organization).await
    }
}

#[tonic::async_trait]
impl MailApi for MailRpc {
    #[tracing::instrument(skip_all, err)]
    async fn get_mail_settings(
        &self,
        request: Request<pb::GetMailSettingsRequest>,
    ) -> Result<Response<pb::MailSettings>, Status> {
        let caller = base::rpc::caller(&request)?;
        let guard = self.read(caller).await?;
        let settings = self.mail.process(GetMailSettings { guard }).await?;
        Ok(Response::new(convert::mail_settings(settings)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn update_mail_settings(
        &self,
        request: Request<pb::UpdateMailSettingsRequest>,
    ) -> Result<Response<pb::MailSettings>, Status> {
        let caller = base::rpc::caller(&request)?;
        let request = request.into_inner();
        let mode = convert::mail_transport_mode(request.mode)?;
        let guard = self.write(caller).await?;
        let settings = self
            .mail
            .process(UpdateMailSettings {
                guard,
                mode,
                notice_sender: request.notice_sender,
            })
            .await?;
        Ok(Response::new(convert::mail_settings(settings)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn list_mail_senders(
        &self,
        request: Request<pb::ListMailSendersRequest>,
    ) -> Result<Response<pb::ListMailSendersResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let guard = self.read(caller).await?;
        let senders = self.mail.process(ListMailSenders { guard }).await?;
        Ok(Response::new(pb::ListMailSendersResponse {
            senders: senders.into_iter().map(convert::mail_sender).collect(),
        }))
    }

    #[tracing::instrument(skip_all, err)]
    async fn create_mail_sender(
        &self,
        request: Request<pb::CreateMailSenderRequest>,
    ) -> Result<Response<pb::MailSender>, Status> {
        let caller = base::rpc::caller(&request)?;
        let request = request.into_inner();
        let settings = convert::sender_settings(
            request.name,
            &request.address,
            request.host,
            request.port,
            request.tls_mode,
            request.remark,
        )?;
        let login = request.login.map(convert::smtp_login).transpose()?;
        let guard = self.write(caller).await?;
        let sender = self
            .mail
            .process(CreateMailSender {
                guard,
                settings,
                login,
                enabled: request.enabled,
            })
            .await?;
        Ok(Response::new(convert::mail_sender(sender)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn update_mail_sender(
        &self,
        request: Request<pb::UpdateMailSenderRequest>,
    ) -> Result<Response<pb::MailSender>, Status> {
        let caller = base::rpc::caller(&request)?;
        let request = request.into_inner();
        let id = convert::sender_id(&request.id)?;
        let settings = convert::sender_settings(
            request.name,
            &request.address,
            request.host,
            request.port,
            request.tls_mode,
            request.remark,
        )?;
        let guard = self.write(caller).await?;
        let sender = self
            .mail
            .process(UpdateMailSender {
                guard,
                id,
                settings,
            })
            .await?;
        Ok(Response::new(convert::mail_sender(sender)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn set_mail_sender_enabled(
        &self,
        request: Request<pb::SetMailSenderEnabledRequest>,
    ) -> Result<Response<pb::MailSender>, Status> {
        let caller = base::rpc::caller(&request)?;
        let id = convert::sender_id(&request.get_ref().id)?;
        let enabled = request.get_ref().enabled;
        let guard = self.write(caller).await?;
        let sender = self
            .mail
            .process(SetMailSenderEnabled { guard, id, enabled })
            .await?;
        Ok(Response::new(convert::mail_sender(sender)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn set_mail_sender_login(
        &self,
        request: Request<pb::SetMailSenderLoginRequest>,
    ) -> Result<Response<pb::MailSender>, Status> {
        let caller = base::rpc::caller(&request)?;
        let request = request.into_inner();
        let id = convert::sender_id(&request.id)?;
        let login = request.login.map(convert::smtp_login).transpose()?;
        let guard = self.write(caller).await?;
        let sender = self
            .mail
            .process(SetMailSenderLogin { guard, id, login })
            .await?;
        Ok(Response::new(convert::mail_sender(sender)))
    }

    #[tracing::instrument(skip_all, err)]
    async fn send_test_email(
        &self,
        request: Request<pb::SendTestEmailRequest>,
    ) -> Result<Response<pb::SendTestEmailResponse>, Status> {
        let caller = base::rpc::caller(&request)?;
        let sender_id = convert::sender_id(&request.get_ref().sender_id)?;
        let to = convert::email_address(&request.get_ref().to_address)?;
        let guard = self.write(caller).await?;
        let answer = self
            .mail
            .process(SendTestEmail {
                guard,
                sender_id,
                to,
            })
            .await?;
        Ok(Response::new(pb::SendTestEmailResponse {
            accepted: answer.accepted,
            reply: answer.reply,
        }))
    }
}
