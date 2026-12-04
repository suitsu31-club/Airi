//! Transport edge: the gRPC services of `app.connection.*`.
//!
//! | Class | Proto                    | Module     | Callable by                                     |
//! |-------|--------------------------|------------|-------------------------------------------------|
//! | `api` | `proto/connection/api/`  | [`api`]    | any authenticated caller, guarded by permission |
//!
//! Handlers are thin adapters: decode, prove the guard, call a service,
//! encode.

pub mod api;
