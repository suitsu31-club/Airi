//! The limit on join requests, per member. Its size comes from
//! `@membership/join_request`, so the bucket is built per call instead of
//! declared as a constant.

use std::time::Duration;
use wakuwaku::entity::redis::collection::token_bucket_limiter::{Rate, TokenBucket};

/// The submissions left to each member, by its ID: `max_submissions`,
/// regained evenly over `find_time_secs`. A `0` counts as `1`.
pub fn submission_bucket(max_submissions: u32, find_time_secs: u64) -> TokenBucket<str> {
    let capacity = u64::from(max_submissions.max(1));
    let rate = Rate::new(capacity, Duration::from_secs(find_time_secs.max(1)));
    TokenBucket::new("membership_join_request_member", capacity, rate)
}
