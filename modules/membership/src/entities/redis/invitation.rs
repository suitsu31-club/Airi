//! The limit on attempts at invitation tokens, per client address. Its size
//! comes from `@membership/invitation`, so the bucket is built per call
//! instead of declared as a constant.

use std::time::Duration;
use wakuwaku::entity::redis::collection::token_bucket_limiter::{Rate, TokenBucket};

/// The attempts left to each client address at inspecting or redeeming
/// invitations, by [`address_name`](base::entities::redis::address_name):
/// `max_attempts`, regained evenly over `find_time_secs`. A `0` counts as
/// `1`.
pub fn attempt_bucket(max_attempts: u32, find_time_secs: u64) -> TokenBucket<str> {
    let capacity = u64::from(max_attempts.max(1));
    let rate = Rate::new(capacity, Duration::from_secs(find_time_secs.max(1)));
    TokenBucket::new("membership_invitation_address", capacity, rate)
}
