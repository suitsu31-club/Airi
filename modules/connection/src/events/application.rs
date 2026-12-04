//! Topic `connection_application`: an application's registration, changes
//! and client secrets.
//!
//! Every event is **public**, published by `connection`
//! (`ApplicationService`, `ClientSecretService`), and has no consumer yet.

use super::event;
use kanau::{RkyvMessageDe, RkyvMessageSer};
use std::hash::DefaultHasher;
use uuid::Uuid;
use wakuwaku::iggy::{IggySuperPartitionName, PartitionKey};

/// Routes events of one application (by its ID) to
/// `connection_application`. `DefaultHasher` is stable while every
/// publisher uses the pinned toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ApplicationKey(pub Uuid);

impl PartitionKey for ApplicationKey {
    type PartitionMerge = DefaultHasher;
    const SUPER_PARTITION_NAME: IggySuperPartitionName =
        IggySuperPartitionName("connection_application");
}

/// **Public event**: an application was registered, with its OIDC client
/// and access rule.
///
/// Published by: `connection` (`ApplicationService`, `CreateApplication`)
/// Consumed by: none yet
/// Route: topic `connection_application`, type tag `1`, keyed by
/// [`ApplicationKey`]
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
pub struct ApplicationCreated {
    pub application_id: Uuid,
}

event!(ApplicationCreated, 1, ApplicationKey, application_id);

/// **Public event**: an application's name, URLs or OIDC settings changed.
///
/// Published by: `connection` (`ApplicationService`, `UpdateApplication`)
/// Consumed by: none yet
/// Route: topic `connection_application`, type tag `2`, keyed by
/// [`ApplicationKey`]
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
pub struct ApplicationUpdated {
    pub application_id: Uuid,
}

event!(ApplicationUpdated, 2, ApplicationKey, application_id);

/// **Public event**: an application was deleted, with its OIDC client,
/// secrets and access rule.
///
/// Published by: `connection` (`ApplicationService`, `DeleteApplication`)
/// Consumed by: none yet
/// Route: topic `connection_application`, type tag `3`, keyed by
/// [`ApplicationKey`]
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
pub struct ApplicationDeleted {
    pub application_id: Uuid,
}

event!(ApplicationDeleted, 3, ApplicationKey, application_id);

/// **Public event**: a confidential client got a new secret; the previous
/// one expires after the rotation's overlap.
///
/// Published by: `connection` (`ClientSecretService`, `RotateClientSecret`)
/// Consumed by: none yet
/// Route: topic `connection_application`, type tag `4`, keyed by
/// [`ApplicationKey`]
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
pub struct ClientSecretRotated {
    pub application_id: Uuid,
    /// The new secret.
    pub secret_id: Uuid,
}

event!(ClientSecretRotated, 4, ApplicationKey, application_id);
