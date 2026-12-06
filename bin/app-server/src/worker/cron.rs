//! The cron worker: runs each module's `CronJob`s in this process.
//!
//! Every replica in a cron mode runs every job, so jobs are idempotent or
//! take a Redis lock themselves.

use super::Services;
use auth::hooks::session_expiry::ExpireSessionsJob;
use auth::services::session::SessionService;
use base::entities::redis::RedisDb;
use base::hooks::audit::DeleteOldAuditRecords;
use base::services::config::ConfigLoader;
use connection::hooks::signing_key::RotateSigningKeysJob;
use connection::hooks::token::ExpireTokenGrantsJob;
use connection::hooks::webhook::{DeleteOldWebhookDeliveriesJob, DispatchWebhooksJob};
use connection::services::signing_key::SigningKeyService;
use connection::services::token::TokenService;
use connection::services::webhook::WebhookService;
use mailer::hooks::mail_retention::DeleteOldMailContent;
use mailer::hooks::stale_mail::FailStaleMail;
use membership::hooks::expiry::{AnnounceExpiringWindows, ExpireWindows};
use membership::hooks::join_request::ExpireJoinRequestsJob;
use membership::hooks::purge::{PurgeDeletedSubjects, PurgeUnenrolledMembers};
use membership::services::authz_cache::MembershipDb;
use notification::hooks::inbox_retention::DeleteOldInboxItems;
use notification::hooks::retention::DeleteOldDeliveryMessages;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};
use wakuwaku::iggy::Publisher;
use wakuwaku::services::cron_job::CronRuntime;

/// Start every job. Must be called within the Tokio runtime.
pub fn start(services: &Services) -> CronRuntime {
    let (_, runtime) = services
        .clone()
        // auth
        .compose_cron_job(|s| ExpireSessionsJob::new(s.provide::<SessionService, _>().clone()))
        // base
        .compose_cron_job(|s| {
            DeleteOldAuditRecords::new(
                s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
                s.provide::<ConfigLoader, _>().clone(),
            )
        })
        // connection
        .compose_cron_job(|s| {
            RotateSigningKeysJob::new(
                s.provide::<SigningKeyService, _>().clone(),
                s.provide::<RedisDb<ReadWrite>, _>().clone(),
            )
        })
        .compose_cron_job(|s| ExpireTokenGrantsJob::new(s.provide::<TokenService, _>().clone()))
        .compose_cron_job(|s| DispatchWebhooksJob::new(s.provide::<WebhookService, _>().clone()))
        .compose_cron_job(|s| {
            DeleteOldWebhookDeliveriesJob::new(s.provide::<WebhookService, _>().clone())
        })
        // mailer
        .compose_cron_job(|s| {
            DeleteOldMailContent::new(
                s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
                s.provide::<ConfigLoader, _>().clone(),
            )
        })
        .compose_cron_job(|s| {
            FailStaleMail::new(
                s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
                s.provide::<ConfigLoader, _>().clone(),
            )
        })
        // membership
        .compose_cron_job(|s| {
            ExpireWindows::new(
                s.provide::<MembershipDb, _>().clone(),
                s.provide::<RedisDb<ReadWrite>, _>().clone(),
                s.provide::<Publisher, _>().clone(),
            )
        })
        .compose_cron_job(|s| {
            AnnounceExpiringWindows::new(
                s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
                s.provide::<RedisDb<ReadWrite>, _>().clone(),
                s.provide::<ConfigLoader, _>().clone(),
                s.provide::<Publisher, _>().clone(),
            )
        })
        .compose_cron_job(|s| {
            PurgeDeletedSubjects::new(
                s.provide::<MembershipDb, _>().clone(),
                s.provide::<ConfigLoader, _>().clone(),
                s.provide::<Publisher, _>().clone(),
            )
        })
        .compose_cron_job(|s| {
            PurgeUnenrolledMembers::new(
                s.provide::<MembershipDb, _>().clone(),
                s.provide::<ConfigLoader, _>().clone(),
                s.provide::<Publisher, _>().clone(),
            )
        })
        .compose_cron_job(|s| {
            ExpireJoinRequestsJob::new(
                s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
                s.provide::<ConfigLoader, _>().clone(),
                s.provide::<Publisher, _>().clone(),
            )
        })
        // notification
        .compose_cron_job(|s| {
            DeleteOldDeliveryMessages::new(
                s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
                s.provide::<ConfigLoader, _>().clone(),
            )
        })
        .compose_cron_job(|s| {
            DeleteOldInboxItems::new(
                s.provide::<Db<PgSource, ReadWrite>, _>().clone(),
                s.provide::<ConfigLoader, _>().clone(),
            )
        })
        .start();
    tracing::info!("cron worker started");
    runtime
}
