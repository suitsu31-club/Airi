//! Small, dependency-light helpers: bearer tokens and their hashes
//! ([`token`]), authentication methods and the factors they count for
//! ([`method`]), the secret name rule ([`name`]), where a sign-in may
//! return to ([`return_target`]), and time conversion ([`time`]).

pub mod method;
pub mod name;
pub mod return_target;
pub mod time;
pub mod token;
