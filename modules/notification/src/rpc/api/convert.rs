//! Conversions between `app.notification.api` messages and domain values.
//! Every malformed value is [`Error::InvalidInput`].

use crate::entities::db::inbox_item::InboxItemEntity;
use crate::services::kind::Category;
use crate::services::mail::{MailSenderView, MailSettingsView};
use crate::services::preference::{CategoryChoices, ChannelChoice};
use app_protobuf::membership::api::PageRequest as PbPageRequest;
use app_protobuf::notification::api as pb;
use base::Error;
use base::rpc::convert::{timestamp, uuid};
use mailer::services::manage::{
    MailerMode, SenderSettings, SmtpLogin, SmtpSenderId, SmtpTlsMode, VALID_SENDER_SETTINGS,
    VALID_SMTP_LOGIN, ValidSenderSettings, ValidSmtpLogin,
};
use membership::services::page::{Page, PageRequest};
use type_safe_data::mail::EmailAddress;
use wakuwaku::proof::{Proven, PureVerifier, ValidateError};
use zeroize::Zeroizing;

/// A category the request names; unspecified or unknown is invalid.
pub(crate) fn category(value: i32) -> Result<Category, Error> {
    match pb::Category::try_from(value) {
        Ok(pb::Category::Security) => Ok(Category::Security),
        Ok(pb::Category::Membership) => Ok(Category::Membership),
        Ok(pb::Category::Administration) => Ok(Category::Administration),
        Ok(pb::Category::Unspecified) | Err(_) => Err(Error::InvalidInput),
    }
}

/// The wire form of a category.
pub(crate) fn category_proto(category: Category) -> pb::Category {
    match category {
        Category::Security => pb::Category::Security,
        Category::Membership => pb::Category::Membership,
        Category::Administration => pb::Category::Administration,
    }
}

/// The wire form of one category's choices.
pub(crate) fn category_choices(choices: CategoryChoices) -> pb::CategoryPreferences {
    pb::CategoryPreferences {
        category: category_proto(choices.category).into(),
        channels: choices.channels.into_iter().map(channel_choice).collect(),
    }
}

fn channel_choice(choice: ChannelChoice) -> pb::ChannelPreference {
    pb::ChannelPreference {
        channel: choice.channel.0.to_owned(),
        enabled: choice.enabled,
    }
}

/// The page a request asks for; an unset page is the first page of the
/// default size, an empty token the first page.
pub(crate) fn page(page: Option<&PbPageRequest>) -> Result<PageRequest, Error> {
    let Some(page) = page else {
        return Ok(PageRequest::default());
    };
    let after = match page.page_token.as_str() {
        "" => None,
        token => Some(uuid(token)?),
    };
    Ok(PageRequest {
        size: page.page_size,
        after,
    })
}

/// The `next_page_token` of a page: the next `after`, or `""` on the last
/// page.
pub(crate) fn next_page_token<T>(page: &Page<T>) -> String {
    page.next.map(|id| id.to_string()).unwrap_or_default()
}

/// The wire form of an inbox item.
pub(crate) fn inbox_item(item: InboxItemEntity) -> pb::InboxItem {
    pb::InboxItem {
        id: item.id.to_string(),
        kind: item.kind,
        title: item.title,
        body: item.body,
        created_at: Some(timestamp(item.created_at)),
        read_at: item.read_at.map(timestamp),
    }
}

/// A count as the wire carries it, saturated.
pub(crate) fn count(count: u64) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// A sender ID the request names.
pub(crate) fn sender_id(text: &str) -> Result<SmtpSenderId, Error> {
    uuid(text).map(SmtpSenderId)
}

/// An email address the request names.
pub(crate) fn email_address(text: &str) -> Result<EmailAddress, Error> {
    EmailAddress::new(text).ok_or(Error::InvalidInput)
}

/// A transport mode the request names; unspecified or unknown is invalid.
pub(crate) fn mail_transport_mode(value: i32) -> Result<MailerMode, Error> {
    match pb::MailTransportMode::try_from(value) {
        Ok(pb::MailTransportMode::Mocked) => Ok(MailerMode::Mocked),
        Ok(pb::MailTransportMode::Smtp) => Ok(MailerMode::Smtp),
        Ok(pb::MailTransportMode::Unspecified) | Err(_) => Err(Error::InvalidInput),
    }
}

/// The wire form of a transport mode.
pub(crate) fn mail_transport_mode_proto(mode: MailerMode) -> pb::MailTransportMode {
    match mode {
        MailerMode::Mocked => pb::MailTransportMode::Mocked,
        MailerMode::Smtp => pb::MailTransportMode::Smtp,
    }
}

/// A TLS mode the request names; unspecified or unknown is invalid.
pub(crate) fn smtp_tls_mode(value: i32) -> Result<SmtpTlsMode, Error> {
    match pb::SmtpTlsMode::try_from(value) {
        Ok(pb::SmtpTlsMode::Starttls) => Ok(SmtpTlsMode::StartTls),
        Ok(pb::SmtpTlsMode::ImplicitTls) => Ok(SmtpTlsMode::ImplicitTls),
        Ok(pb::SmtpTlsMode::Plaintext) => Ok(SmtpTlsMode::Plaintext),
        Ok(pb::SmtpTlsMode::Unspecified) | Err(_) => Err(Error::InvalidInput),
    }
}

/// The wire form of a TLS mode.
pub(crate) fn smtp_tls_mode_proto(mode: SmtpTlsMode) -> pb::SmtpTlsMode {
    match mode {
        SmtpTlsMode::StartTls => pb::SmtpTlsMode::Starttls,
        SmtpTlsMode::ImplicitTls => pb::SmtpTlsMode::ImplicitTls,
        SmtpTlsMode::Plaintext => pb::SmtpTlsMode::Plaintext,
    }
}

/// `value` proven by `verifier`; a denial is invalid input.
fn proven<T, P>(verifier: &PureVerifier<T, P>, value: T) -> Result<Proven<T, P>, Error> {
    match verifier.prove(value) {
        Ok(proven) => Ok(proven),
        Err(ValidateError::Deny(_)) => Err(Error::InvalidInput),
        Err(ValidateError::IoError(never)) => match never {},
    }
}

/// A sender's settings as the request carries them.
pub(crate) fn sender_settings(
    name: String,
    address: &str,
    host: String,
    port: u32,
    tls_mode: i32,
    remark: String,
) -> Result<Proven<SenderSettings, ValidSenderSettings>, Error> {
    let settings = SenderSettings {
        name,
        address: email_address(address)?,
        host,
        port: u16::try_from(port).map_err(|_| Error::InvalidInput)?,
        tls_mode: smtp_tls_mode(tls_mode)?,
        remark,
    };
    proven(&VALID_SENDER_SETTINGS, settings)
}

/// SMTP credentials as the request carries them.
pub(crate) fn smtp_login(login: pb::SmtpLogin) -> Result<Proven<SmtpLogin, ValidSmtpLogin>, Error> {
    let login = SmtpLogin {
        username: Zeroizing::new(login.username),
        password: Zeroizing::new(login.password),
    };
    proven(&VALID_SMTP_LOGIN, login)
}

/// The wire form of a sender.
pub(crate) fn mail_sender(view: MailSenderView) -> pb::MailSender {
    let sender = view.sender;
    pb::MailSender {
        id: sender.id.0.to_string(),
        name: sender.name,
        address: sender.address.to_string(),
        host: sender.host,
        port: u32::from(sender.port),
        tls_mode: smtp_tls_mode_proto(sender.tls_mode).into(),
        has_login: sender.has_credentials,
        enabled: sender.enabled,
        remark: sender.remark,
        sends_notices: view.sends_notices,
        created_at: Some(timestamp(sender.created_at)),
        updated_at: Some(timestamp(sender.updated_at)),
    }
}

/// The wire form of the mail settings.
pub(crate) fn mail_settings(view: MailSettingsView) -> pb::MailSettings {
    pb::MailSettings {
        mode: mail_transport_mode_proto(view.transport.mode).into(),
        notice_sender: view.notice_sender,
        secret_key_set: view.transport.secret_key_set,
    }
}
