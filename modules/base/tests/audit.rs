//! The audit log's SQL: storing records, filtering and paging them, the
//! record a setting's change writes, and the append-only trigger.
//!
//! Needs PostgreSQL (`DATABASE_URL`; each test gets a fresh database).

use base::config::AuditConfig;
use base::entities::db::audit_record::{
    AuditFilter, AuditRecordEntity, InsertAuditRecords, ListAuditRecords,
};
use base::entities::db::config::UpsertModuleConfig;
use kanau::processor::Processor;
use rebac::Subject;
use serde_json::json;
use sqlx::PgPool;
use std::net::{IpAddr, Ipv4Addr};
use time::{Date, Month, PrimitiveDateTime, Time};
use uuid::{Builder, Uuid};
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Db, ReadWrite};

fn db(pool: PgPool) -> Db<PgSource, ReadWrite> {
    Db::new(PgSource::new(pool))
}

/// Midnight UTC on 2026-01-01 plus `hour` hours.
fn at(hour: u8) -> PrimitiveDateTime {
    let date = Date::from_calendar_date(2026, Month::January, 1).unwrap();
    PrimitiveDateTime::new(date, Time::from_hms(hour, 0, 0).unwrap())
}

/// The UUID v7 of a record at `hour`, ordered by it and the same each call.
fn id(hour: u8) -> Uuid {
    let secs: u64 = at(hour).assume_utc().unix_timestamp().try_into().unwrap();
    Builder::from_unix_timestamp_millis(secs * 1000, &[0; 10]).into_uuid()
}

/// A record of the system at `hour`, with nothing else set.
fn record(hour: u8, action: &str) -> AuditRecordEntity {
    AuditRecordEntity {
        id: id(hour),
        occurred_at: at(hour),
        action: action.into(),
        actor: None,
        credential_id: None,
        subject: None,
        flow_id: None,
        ip: None,
        user_agent: None,
        details: json!({}),
    }
}

async fn list(db: &Db<PgSource, ReadWrite>, filter: AuditFilter) -> Vec<Uuid> {
    db.process(ListAuditRecords {
        filter,
        before: Uuid::max(),
        limit: 100,
    })
    .await
    .unwrap()
    .into_iter()
    .map(|record| record.id)
    .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn stores_records_faithfully_once(pool: PgPool) {
    let db = db(pool);
    let member = Uuid::now_v7();
    let account = Uuid::now_v7();
    let full = AuditRecordEntity {
        actor: Some(Subject::Member(member)),
        credential_id: Some(Uuid::now_v7()),
        subject: Some(Subject::ServiceAccount(account)),
        flow_id: Some(Uuid::now_v7()),
        ip: Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1))),
        user_agent: Some("agent".into()),
        details: json!({"secret_id": "x", "stepped_up": true}),
        ..record(2, "auth.secret.issued")
    };
    let reverse = AuditRecordEntity {
        actor: Some(Subject::ServiceAccount(account)),
        subject: Some(Subject::Member(member)),
        ..record(1, "auth.session.ended")
    };
    let empty = record(0, "base.config.changed");
    let stored = db
        .process(InsertAuditRecords {
            records: vec![full.clone(), reverse.clone(), empty.clone()],
        })
        .await
        .unwrap();
    assert_eq!(stored, 3);

    let all = db
        .process(ListAuditRecords {
            filter: AuditFilter::default(),
            before: Uuid::max(),
            limit: 100,
        })
        .await
        .unwrap();
    assert_eq!(all, vec![full.clone(), reverse, empty]);

    // A redelivered event stores nothing, even if it differs.
    let again = AuditRecordEntity {
        action: "auth.other.thing".into(),
        ..full
    };
    let stored = db
        .process(InsertAuditRecords {
            records: vec![again],
        })
        .await
        .unwrap();
    assert_eq!(stored, 0);
    assert_eq!(list(&db, AuditFilter::default()).await.len(), 3);
}

#[sqlx::test(migrations = "../../migrations")]
async fn lists_by_filter_newest_first(pool: PgPool) {
    let db = db(pool);
    let alice = Uuid::now_v7();
    let bob = Uuid::now_v7();
    let records = vec![
        AuditRecordEntity {
            actor: Some(Subject::Member(alice)),
            subject: Some(Subject::Member(alice)),
            ..record(1, "auth.sign_in.failed")
        },
        AuditRecordEntity {
            actor: Some(Subject::Member(alice)),
            subject: Some(Subject::Member(bob)),
            ..record(2, "auth.sign_in_x.failed")
        },
        AuditRecordEntity {
            subject: Some(Subject::Member(bob)),
            ..record(3, "auth.sign_in.succeeded")
        },
        record(4, "auth.sign_in"),
        record(5, "base.config.changed"),
    ];
    db.process(InsertAuditRecords { records }).await.unwrap();

    assert_eq!(
        list(&db, AuditFilter::default()).await,
        vec![id(5), id(4), id(3), id(2), id(1)],
        "newest first"
    );
    let actor = AuditFilter {
        actor: Some(alice),
        ..AuditFilter::default()
    };
    assert_eq!(list(&db, actor).await, vec![id(2), id(1)]);
    let subject = AuditFilter {
        subject: Some(bob),
        ..AuditFilter::default()
    };
    assert_eq!(list(&db, subject).await, vec![id(3), id(2)]);
    let exact = AuditFilter {
        action: Some("auth.sign_in.failed".into()),
        ..AuditFilter::default()
    };
    assert_eq!(list(&db, exact).await, vec![id(1)]);
    let prefix = AuditFilter {
        action: Some("auth.sign_in".into()),
        ..AuditFilter::default()
    };
    assert_eq!(
        list(&db, prefix).await,
        vec![id(4), id(3), id(1)],
        "a prefix matches whole segments only"
    );
    let window = AuditFilter {
        since: Some(at(2)),
        until: Some(at(4)),
        ..AuditFilter::default()
    };
    assert_eq!(
        list(&db, window).await,
        vec![id(3), id(2)],
        "since is inclusive, until exclusive"
    );
    let combined = AuditFilter {
        subject: Some(bob),
        action: Some("auth.sign_in".into()),
        ..AuditFilter::default()
    };
    assert_eq!(list(&db, combined).await, vec![id(3)]);

    let page = db
        .process(ListAuditRecords {
            filter: AuditFilter::default(),
            before: id(4),
            limit: 2,
        })
        .await
        .unwrap();
    let page: Vec<_> = page.into_iter().map(|record| record.id).collect();
    assert_eq!(
        page,
        vec![id(3), id(2)],
        "below the cursor, up to the limit"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn records_each_config_change(pool: PgPool) {
    let db = db(pool);
    let member = Uuid::now_v7();
    let credential = Uuid::now_v7();
    // The operator's CLI first, then a member: newest first below.
    for (seconds, actor) in [
        (60, None),
        (120, Some((Subject::Member(member), credential))),
    ] {
        db.process(UpsertModuleConfig {
            value: AuditConfig {
                delete_records_older_than: seconds,
            },
            actor,
        })
        .await
        .unwrap();
    }
    let records = db
        .process(ListAuditRecords {
            filter: AuditFilter::default(),
            before: Uuid::max(),
            limit: 100,
        })
        .await
        .unwrap();
    assert_eq!(records.len(), 2, "one record per change");
    for record in &records {
        assert_eq!(record.action, "base.config.changed");
        assert_eq!(record.details, json!({"key": "@base/audit"}));
        assert_eq!(record.subject, None);
    }
    assert_eq!(records[0].actor, Some(Subject::Member(member)));
    assert_eq!(records[0].credential_id, Some(credential));
    assert_eq!(records[1].actor, None);
    assert_eq!(records[1].credential_id, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn refuses_updates(pool: PgPool) {
    let db = db(pool.clone());
    let stored = record(1, "base.config.changed");
    db.process(InsertAuditRecords {
        records: vec![stored.clone()],
    })
    .await
    .unwrap();
    let updated =
        sqlx::query(r#"UPDATE "base"."audit_record" SET "action" = 'base.x.y' WHERE "id" = $1"#)
            .bind(stored.id)
            .execute(&pool)
            .await;
    let error = updated.unwrap_err();
    let code = error.as_database_error().unwrap().code().unwrap();
    assert_eq!(code, "23001", "restrict_violation");
    assert_eq!(list(&db, AuditFilter::default()).await, vec![stored.id]);
}
