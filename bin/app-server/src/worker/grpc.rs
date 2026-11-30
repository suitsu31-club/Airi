//! The gRPC worker: serves each module's `rpc` servers and
//! `grpc.health.v1.Health` on one listener.

use super::Services;
use crate::health_check::HealthCheck;
use anyhow::Context;
use app_protobuf::membership::api::group_service_server::GroupServiceServer;
use app_protobuf::membership::api::member_service_server::MemberServiceServer;
use app_protobuf::membership::api::role_service_server::RoleServiceServer;
use app_protobuf::membership::api::service_account_service_server::ServiceAccountServiceServer;
use membership::rpc::{GroupRpc, MemberRpc, RoleRpc, ServiceAccountRpc};
use membership::services::group::GroupService;
use membership::services::member::MemberService;
use membership::services::resolver::PermissionResolver;
use membership::services::role::RoleService;
use membership::services::service_account::ServiceAccountService;
use std::net::SocketAddr;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tonic::service::Routes;
use tonic::transport::Server;
use tonic::transport::server::TcpIncoming;

/// Bind `listen` and serve on it until `shutdown` is cancelled; then the
/// server stops accepting and finishes the requests in flight.
pub fn spawn(
    services: &Services,
    listen: SocketAddr,
    health: &HealthCheck,
    shutdown: CancellationToken,
) -> anyhow::Result<JoinHandle<Result<(), tonic::transport::Error>>> {
    let incoming = TcpIncoming::bind(listen)
        .with_context(|| format!("binding the gRPC listener to {listen} (GRPC_LISTEN)"))?;

    let (_, register) = services
        .clone()
        .compose_grpc_service(|_| health.grpc_service())
        // membership: every call needs the `Caller` the auth interceptor
        // (#30) puts in the request; until then they answer UNAUTHENTICATED.
        .compose_grpc_service(|s| {
            MemberServiceServer::new(MemberRpc::new(
                s.provide::<MemberService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            ServiceAccountServiceServer::new(ServiceAccountRpc::new(
                s.provide::<ServiceAccountService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            GroupServiceServer::new(GroupRpc::new(
                s.provide::<GroupService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .compose_grpc_service(|s| {
            RoleServiceServer::new(RoleRpc::new(
                s.provide::<RoleService, _>().clone(),
                s.provide::<PermissionResolver, _>().clone(),
            ))
        })
        .into_router_fn();
    let router = register(Server::builder().add_routes(Routes::default()));

    tracing::info!(%listen, "gRPC worker listening");
    Ok(tokio::spawn(router.serve_with_incoming_shutdown(
        incoming,
        shutdown.cancelled_owned(),
    )))
}
