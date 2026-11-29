//! Transaction-scoped PostgreSQL advisory locks, which serialize the
//! transaction flows that check a rule across rows (the group tree's shape,
//! the last root holder).

use sqlx::PgConnection;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Execute, Query};

/// Held by every flow that changes the group tree's shape.
pub const GROUP_TREE_LOCK: i64 = 0x6d62_7273_6870_0001;
/// Held by every flow that can take root from its last active holder.
pub const ROOT_HOLDERS_LOCK: i64 = 0x6d62_7273_6870_0002;

/// Wait for the advisory lock with this key; it is released when the
/// transaction ends. Run it only inside a transaction flow: on its own it
/// would be released at once.
#[derive(Debug, Clone, Copy)]
pub struct AdvisoryXactLock(pub i64);

impl Query for AdvisoryXactLock {
    type Effect = ();
}

impl Execute<PgSource> for AdvisoryXactLock {
    type Output = ();
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        sqlx::query_file!("sql/advisory_xact_lock.sql", self.0)
            .fetch_one(conn)
            .await?;
        Ok(())
    }
}
