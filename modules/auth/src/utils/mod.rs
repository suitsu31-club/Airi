//! Small, dependency-light helpers: bearer tokens and their hashes
//! ([`token`]), the stored names of authentication methods ([`method`]),
//! the secret name rule ([`name`]), and time conversion ([`time`]).

pub mod method;
pub mod name;
pub mod time;
pub mod token;
