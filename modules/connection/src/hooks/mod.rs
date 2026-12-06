//! Background reactors that run outside the request path: back-channel
//! logout when a session ends ([`logout`]), the signing key rotation job
//! ([`signing_key`]), the token grant cleanup job ([`token`]) and outbound
//! lifecycle webhooks ([`webhook`]).

pub mod logout;
pub mod signing_key;
pub mod token;
pub mod webhook;
