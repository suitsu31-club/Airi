//! The `edge` class: the gRPC services of `app.auth.edge`, callable only
//! by the web server (`base::rpc::edge`). Never mount one on the api
//! listener.
//!
//! - [`SignInRpc`] — `SignInService`: the sign-in and step-up flows;
//! - [`PasskeySignInRpc`] — `PasskeySignInService`: passkeys in a flow;
//! - [`PasswordSignInRpc`] — `PasswordSignInService`: passwords in a flow;
//! - [`TotpSignInRpc`] — `TotpSignInService`: TOTP and recovery codes in a
//!   flow;
//! - [`EmailCodeSignInRpc`] — `EmailCodeSignInService`: mailed codes and
//!   links in a flow;
//! - [`UpstreamSignInRpc`] — `UpstreamSignInService`: upstream providers
//!   in a flow, and linking an account.
//!
//! A handler reads the visitor's address and user agent with
//! `base::rpc::edge::client`, which also fails the call off the edge
//! listener, then calls the service. The flow decides everything; no
//! handler holds a rule.

mod email_code;
mod passkey;
mod password;
mod sign_in;
mod totp;
mod upstream;

pub use email_code::EmailCodeSignInRpc;
pub use passkey::PasskeySignInRpc;
pub use password::PasswordSignInRpc;
pub use sign_in::SignInRpc;
pub use totp::TotpSignInRpc;
pub use upstream::UpstreamSignInRpc;
