//! Who holds root: the guard behind "root cannot lose its last holder", and
//! behind "the first administrator is created once".

use crate::entities::db::grant::OrganizationRoleGrantEntity;
use crate::entities::db::member::{MemberEntity, MemberId};
use sqlx::PgConnection;
use wakuwaku::entity::sqlx::backend::PgSource;
use wakuwaku::entity::{Execute, Query, Read};

/// How many `active` members other than `except` hold a root grant. Root
/// grants have no validity window, so every row counts. Run it inside a flow
/// that holds [`ROOT_HOLDERS_LOCK`](crate::entities::db::lock::ROOT_HOLDERS_LOCK)
/// before removing a root holder, and refuse when it is `0` and `except` is
/// an active holder.
#[derive(Debug)]
pub struct OtherActiveRootHolders {
    pub except: MemberId,
}

impl Query for OtherActiveRootHolders {
    type Effect = (Read<OrganizationRoleGrantEntity>, Read<MemberEntity>);
}

impl Execute<PgSource> for OtherActiveRootHolders {
    type Output = i64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let row = sqlx::query_file!("sql/other_active_root_holders.sql", self.except as MemberId)
            .fetch_one(conn)
            .await?;
        Ok(row.count)
    }
}

/// How many members that are `invited` or `active` hold a root grant: those
/// who administer, or will once they enrol. Run it inside a flow that holds
/// [`ROOT_HOLDERS_LOCK`](crate::entities::db::lock::ROOT_HOLDERS_LOCK)
/// before creating a first administrator, and refuse when it isn't `0`.
#[derive(Debug, Clone, Copy)]
pub struct PresentRootHolders;

impl Query for PresentRootHolders {
    type Effect = (Read<OrganizationRoleGrantEntity>, Read<MemberEntity>);
}

impl Execute<PgSource> for PresentRootHolders {
    type Output = i64;
    type Error = sqlx::Error;

    #[tracing::instrument(skip_all, err)]
    async fn execute(self, conn: &mut PgConnection) -> Result<Self::Output, Self::Error> {
        let row = sqlx::query_file!("sql/present_root_holders.sql")
            .fetch_one(conn)
            .await?;
        Ok(row.count)
    }
}
