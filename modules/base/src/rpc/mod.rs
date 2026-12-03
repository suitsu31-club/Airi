//! Transport edge: gRPC service implementations.
//!
//! This is where the protobuf-generated service traits (from the `app_protobuf`
//! crate) are implemented. An RPC impl is a thin adapter: it decodes the
//! request, calls into [`services`](crate::services) (or
//! [`entities`](crate::entities) directly for trivial reads), and encodes the
//! reply. Keep business logic in services — RPC handlers should only translate
//! between the wire format and domain types. [`crate::Error`] converts into
//! `tonic::Status`, so `?` on a service call is enough.
//!
//! A service belongs to one of two classes. Its proto package, its module
//! here and the listener `app-server` mounts it on all carry the class:
//!
//! | Class  | Proto                  | Module      | Callable by                                    |
//! |--------|------------------------|-------------|------------------------------------------------|
//! | `api`  | `proto/<module>/api/`  | `rpc::api`  | any authenticated caller (`base::rpc::caller`) |
//! | `edge` | `proto/<module>/edge/` | `rpc::edge` | the web server only (`base::rpc::edge`)        |
//!
//! An `api` handler proves the caller's permission before it calls a
//! service. An `edge` handler states facts no other client may state, so an
//! `edge` service is never mounted on the api listener.
//!
//! Declare each service in its own submodule of its class and re-export the
//! concrete type from the class module, so the `app-server` binary can mount
//! it with
//! `ServiceBuilder::grpc_service::<ExampleServer<_>, ExampleServiceImpl, _>(ExampleServer::new)`:
//!
//! ```ignore
//! // rpc/api/mod.rs
//! mod example_service;
//! pub use example_service::ExampleServiceImpl;
//! ```
//!
//! ```ignore
//! use kanau::processor::Processor;
//! use tonic::{Request, Response, Status};
//! use wakuwaku::ServiceCreation;
//!
//! use crate::services::{DoSomething, ExampleService};
//!
//! pub struct ExampleServiceImpl {
//!     example: ExampleService,
//! }
//!
//! impl ServiceCreation for ExampleServiceImpl {
//!     type Dep = ExampleService;
//!     fn create_service(example: ExampleService) -> Self {
//!         Self { example }
//!     }
//! }
//!
//! #[tonic::async_trait]
//! impl app_protobuf::base::api::example_server::Example for ExampleServiceImpl {
//!     #[tracing::instrument(skip_all, err)]
//!     async fn do_something(
//!         &self,
//!         request: Request<app_protobuf::base::api::DoSomethingRequest>,
//!     ) -> Result<Response<app_protobuf::base::api::DoSomethingReply>, Status> {
//!         let req = request.into_inner();
//!         let id = req.id.parse().map_err(|_| crate::Error::InvalidInput)?;
//!         self.example.process(DoSomething { id }).await?;
//!         Ok(Response::new(app_protobuf::base::api::DoSomethingReply::default()))
//!     }
//! }
//! ```

pub mod convert;
pub mod edge;

use rebac::{Action, Object};
use std::time::Duration;
use tonic::metadata::MetadataValue;
use wakuwaku::proof::{CheckOrder, Predicate, Proven, ValidateContext, prove};

/// Metadata key of the whole seconds to wait before trying again, on the
/// `RESOURCE_EXHAUSTED` status of [`resource_exhausted`].
pub const RETRY_AFTER_METADATA: &str = "retry-after";

/// `RESOURCE_EXHAUSTED` with `message`, and [`RETRY_AFTER_METADATA`] when
/// waiting `retry_after` helps.
pub fn resource_exhausted(message: &'static str, retry_after: Option<Duration>) -> tonic::Status {
    let mut status = tonic::Status::resource_exhausted(message);
    if let Some(wait) = retry_after {
        // Rounded up: a retry a moment early would be refused again.
        let secs = wait
            .as_secs()
            .saturating_add(u64::from(wait.subsec_nanos() > 0));
        status
            .metadata_mut()
            .insert(RETRY_AFTER_METADATA, MetadataValue::from(secs));
    }
    status
}

/// The authenticated caller of `request`, put in its extensions by `auth`'s
/// `AuthLayer`. `UNAUTHENTICATED` while there is none.
pub fn caller<T>(request: &tonic::Request<T>) -> Result<rebac::Caller, tonic::Status> {
    request
        .extensions()
        .get::<rebac::Caller>()
        .cloned()
        .ok_or_else(|| tonic::Status::unauthenticated("no authenticated caller"))
}

/// Prove `P` for `caller` acting on `object` with `resolver`; a denial is
/// [`PermissionsDenied`](crate::Error::PermissionsDenied).
pub async fn guard<O, P>(
    resolver: &P::Ctx,
    caller: rebac::Caller,
    object: O,
) -> Result<Proven<Action<O>, P>, crate::Error>
where
    O: Object,
    P: Predicate<Action<O>>,
    <P::Ctx as ValidateContext>::IoError: Into<crate::Error>,
{
    prove::<_, P>(
        Action::new(caller, object),
        resolver,
        CheckOrder::Sequential,
    )
    .await
    .map_err(crate::Error::from)
}
