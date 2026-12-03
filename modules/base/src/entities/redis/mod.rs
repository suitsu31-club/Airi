//! Redis entities: cached and ephemeral state.
//!
//! Put your Redis-backed types here — one submodule per key kind (sessions,
//! one-time tokens, rate-limit counters, and so on).
//!
//! Redis is a data source like PostgreSQL (`wakuwaku::entity::redis`): a
//! [`RedisDb`]`<ReadOnly | ReadWrite>` handle runs typed queries. Prefer
//! the ready-made collections — `Cache` / `HashedCache` (values with a TTL),
//! `Lock` / `RwLock`, `TokenBucket` — declared as `const` values whose methods
//! build queries. Each collection gets its own namespace, prefixed with the
//! module name. Bodies implement kanau's `MessageSer` / `MessageDe`; derive the
//! `rkyv` traits plus `RkyvMessageSer` / `RkyvMessageDe`. Key types implement
//! `wakuwaku::entity::redis::Name` (strings and integers already do).
//!
//! ```ignore
//! use std::io::Write;
//! use std::time::Duration;
//!
//! use kanau::{RkyvMessageDe, RkyvMessageSer};
//! use wakuwaku::entity::redis::Name;
//! use wakuwaku::entity::redis::collection::cache::Cache;
//!
//! #[derive(Debug, Clone, Copy)]
//! pub struct ExampleId(pub uuid::Uuid);
//!
//! impl Name for ExampleId {
//!     fn write_name(&self, key: &mut Vec<u8>) {
//!         // Writing to a `Vec` never fails.
//!         let _ = write!(key, "{}", self.0);
//!     }
//! }
//!
//! #[derive(
//!     Debug, Clone,
//!     rkyv::Archive, rkyv::Serialize, rkyv::Deserialize,
//!     RkyvMessageSer, RkyvMessageDe,
//! )]
//! pub struct ExampleCache {
//!     pub value: u64,
//! }
//!
//! /// `redis.process(EXAMPLE_CACHE.get(&id))`, `.put(&id, body)`, `.remove(&id)`.
//! pub const EXAMPLE_CACHE: Cache<ExampleId, ExampleCache> =
//!     Cache::new("base.example", Duration::from_secs(300));
//! ```
//!
//! For a command the collections don't cover, write a query yourself:
//! [`Query`](wakuwaku::entity::Query) plus
//! `Execute<RedisSource<C>>` for `C: redis::aio::ConnectionLike + Clone + Send + Sync`,
//! failing with `redis::RedisError`.

pub mod config;

use redis::aio::ConnectionManager;
use std::net::IpAddr;
use wakuwaku::entity::Db;
use wakuwaku::entity::redis::RedisSource;

/// The Redis handle every module takes, with capability `Cap`.
///
/// Its [`ConnectionManager`] reconnects once Redis restarts or drops the
/// connection; wakuwaku's default `MultiplexedConnection` never does, so a
/// single Redis restart would break every query until the process restarts.
pub type RedisDb<Cap> = Db<RedisSource<ConnectionManager>, Cap>;

/// The name a client address is rate limited under: itself for IPv4, its
/// /64 for IPv6, where one client holds a whole prefix.
pub fn address_name(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => {
            let [a, b, c, d, ..] = ip.segments();
            format!("{a:x}:{b:x}:{c:x}:{d:x}::/64")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ipv6_client_is_limited_by_its_prefix() {
        let limited = |ip: &str| address_name(ip.parse().unwrap());

        assert_eq!(limited("203.0.113.7"), "203.0.113.7");
        assert_eq!(limited("2001:db8:1:2:3:4:5:6"), "2001:db8:1:2::/64");
        assert_eq!(
            limited("2001:db8:1:2:3:4:5:6"),
            limited("2001:db8:1:2:ffff::1")
        );
        assert_ne!(limited("2001:db8:1:2::1"), limited("2001:db8:1:3::1"));
    }
}
