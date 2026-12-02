//! Topic `membership_service_account`: a service account's lifecycle.
//!
//! Every event is **public**, published by `membership`
//! (`ServiceAccountService`, and the purge job for
//! [`ServiceAccountPurged`]), and has no consumer yet.

use super::event;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::hash::DefaultHasher;
use uuid::Uuid;
use wakuwaku::iggy::{IggySuperPartitionName, PartitionKey};

/// Routes events of one service account (by its ID) to
/// `membership_service_account`. `DefaultHasher` is stable while every
/// publisher uses the pinned toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ServiceAccountKey(pub Uuid);

impl PartitionKey for ServiceAccountKey {
    type PartitionMerge = DefaultHasher;
    const SUPER_PARTITION_NAME: IggySuperPartitionName =
        IggySuperPartitionName("membership_service_account");
}

/// **Public event**: a service account was created, active.
///
/// Published by: `membership` (`CreateServiceAccount`)
/// Consumed by: none yet
/// Route: topic `membership_service_account`, type tag `1`, keyed by
/// [`ServiceAccountKey`]
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub struct ServiceAccountCreated {
    pub service_account_id: Uuid,
}

event!(
    ServiceAccountCreated,
    1,
    ServiceAccountKey,
    service_account_id
);

/// **Public event**: a service account's display name or username changed.
///
/// Published by: `membership` (`UpdateServiceAccount`,
/// `ChangeServiceAccountUsername`)
/// Consumed by: none yet
/// Route: topic `membership_service_account`, type tag `2`, keyed by
/// [`ServiceAccountKey`]
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub struct ServiceAccountUpdated {
    pub service_account_id: Uuid,
}

event!(
    ServiceAccountUpdated,
    2,
    ServiceAccountKey,
    service_account_id
);

/// **Public event**: a service account was suspended; every check is denied.
///
/// Published by: `membership` (`SuspendServiceAccount`)
/// Consumed by: none (`auth` rejects its secrets while it is not active)
/// Route: topic `membership_service_account`, type tag `3`, keyed by
/// [`ServiceAccountKey`]
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub struct ServiceAccountSuspended {
    pub service_account_id: Uuid,
}

event!(
    ServiceAccountSuspended,
    3,
    ServiceAccountKey,
    service_account_id
);

/// **Public event**: a suspended service account is active again.
///
/// Published by: `membership` (`ReinstateServiceAccount`)
/// Consumed by: none yet
/// Route: topic `membership_service_account`, type tag `4`, keyed by
/// [`ServiceAccountKey`]
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub struct ServiceAccountReinstated {
    pub service_account_id: Uuid,
}

event!(
    ServiceAccountReinstated,
    4,
    ServiceAccountKey,
    service_account_id
);

/// **Public event**: a service account was deleted. It stays restorable
/// until `purge_after_unix_ms`, then [`ServiceAccountPurged`] follows.
///
/// Published by: `membership` (`DeleteServiceAccount`)
/// Consumed by: none yet
/// Route: topic `membership_service_account`, type tag `5`, keyed by
/// [`ServiceAccountKey`]
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub struct ServiceAccountDeleted {
    pub service_account_id: Uuid,
    /// Unix milliseconds after which the purge job may delete it.
    pub purge_after_unix_ms: i64,
}

event!(
    ServiceAccountDeleted,
    5,
    ServiceAccountKey,
    service_account_id
);

/// **Public event**: a deleted service account was restored, and is active
/// again.
///
/// Published by: `membership` (`RestoreServiceAccount`)
/// Consumed by: none yet
/// Route: topic `membership_service_account`, type tag `6`, keyed by
/// [`ServiceAccountKey`]
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub struct ServiceAccountRestored {
    pub service_account_id: Uuid,
}

event!(
    ServiceAccountRestored,
    6,
    ServiceAccountKey,
    service_account_id
);

/// **Public event**: the service account's row is gone, with its
/// memberships and grants.
///
/// Published by: `membership` (the purge job)
/// Consumed by: none yet
/// Route: topic `membership_service_account`, type tag `7`, keyed by
/// [`ServiceAccountKey`]
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
    RkyvMessageSer,
    RkyvMessageDe,
)]
pub struct ServiceAccountPurged {
    pub service_account_id: Uuid,
}

event!(
    ServiceAccountPurged,
    7,
    ServiceAccountKey,
    service_account_id
);
