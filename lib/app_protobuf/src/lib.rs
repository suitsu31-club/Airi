//! # `app_protobuf`
//!
//! Generated gRPC/protobuf types shared across the workspace.
//!
//! Protobuf definitions live in the workspace `proto/` directory. Add a
//! `build.rs` to this crate that compiles them with `tonic-prost-build` (already
//! declared as a build dependency in `Cargo.toml`), then re-export each
//! generated package as a module via `tonic::include_proto!`. Both the
//! `app-server` binary and the business modules under `modules/` depend on this
//! crate for their request/reply types and service traits.
//!
//! ## Adding a service
//!
//! 1. Put your `.proto` files under `proto/<module>/<class>/` (for example
//!    `proto/base/api/example.proto`) with a package name such as
//!    `app.base.api`. The class is `api` or `edge`; `base::rpc` describes
//!    them.
//! 2. List them in `build.rs` and compile them with `tonic-prost-build`,
//!    building both the server and client.
//! 3. Re-export the generated package here:
//!
//! ```ignore
//! pub mod base {
//!     pub mod api {
//!         tonic::include_proto!("app.base.api");
//!     }
//! }
//! ```
//!
//! Keep conversions between protobuf types and domain types (`sqlx`, `time`,
//! `uuid`, …) in this crate too, so every consumer shares one implementation.

#![deny(clippy::unwrap_used)]
#![deny(clippy::expect_used)]
#![deny(clippy::panic)]
#![allow(
    clippy::doc_lazy_continuation,
    reason = "prost-build reflows the list items of a proto comment with an indentation of its own"
)]

/// The `base` module: `proto/base/`.
pub mod base {
    /// The `edge` services: callable only by the web server.
    pub mod edge {
        tonic::include_proto!("app.base.edge");
    }
}

/// The `auth` module: `proto/auth/`.
pub mod auth {
    /// The `api` services: callable by any authenticated caller, each call
    /// guarded by the permission proof.
    pub mod api {
        tonic::include_proto!("app.auth.api");
    }

    /// The `edge` services: callable only by the web server.
    pub mod edge {
        tonic::include_proto!("app.auth.edge");
    }
}

/// The `connection` module: `proto/connection/`.
pub mod connection {
    /// The `api` services: callable by any authenticated caller, each call
    /// guarded by the permission proof.
    pub mod api {
        tonic::include_proto!("app.connection.api");
    }

    /// The `edge` services: callable only by the web server.
    pub mod edge {
        tonic::include_proto!("app.connection.edge");
    }
}

/// The `membership` module: `proto/membership/`.
pub mod membership {
    /// The `api` services: callable by any authenticated caller, each call
    /// guarded by the permission proof.
    pub mod api {
        tonic::include_proto!("app.membership.api");
    }

    /// The `edge` services: callable only by the web server.
    pub mod edge {
        tonic::include_proto!("app.membership.edge");
    }
}

/// The `notification` module: `proto/notification/`.
pub mod notification {
    /// The `api` services: callable by any authenticated caller, each call
    /// guarded by the permission proof.
    pub mod api {
        tonic::include_proto!("app.notification.api");
    }
}

/// The `example` module: `proto/example/`. A module of your own gets a
/// block like this one.
pub mod example {
    /// The `api` services: callable by any authenticated caller, each call
    /// guarded by the permission proof.
    pub mod api {
        tonic::include_proto!("app.example.api");
    }
}
