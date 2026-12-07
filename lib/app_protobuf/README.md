# `app_protobuf`

Shared crate holding the generated gRPC/protobuf types for the whole workspace.

## What it does

- Holds the `build.rs` that compiles the `.proto` files in the workspace
  [`proto/`](../../proto) directory with `tonic-prost-build`.
- Re-exports each generated package as a Rust module via
  `tonic::include_proto!`.
- Hosts conversions between protobuf types and domain types (`sqlx`, `time`,
  `uuid`, …) so every consumer shares one implementation.

Both the [`app-server`](../../bin/app-server) binary and the business modules
under [`modules/`](../../modules) depend on this crate.

## Adding a service

1. Write your `.proto` under `proto/<module>/<class>/`, e.g.
   `proto/base/api/example.proto`, with a package name like `app.base.api`.
   The class is `api` (any authenticated caller) or `edge` (the web server
   only).
2. List the file in `PROTOS` in `build.rs`, which compiles the server and
   the client with `tonic-prost-build`.
3. Re-export the generated package in `src/lib.rs`:

   ```rust,ignore
   pub mod base {
       pub mod api {
           tonic::include_proto!("app.base.api");
       }
   }
   ```

4. Implement the generated service trait in the owning module's `rpc/` layer.

## Why a single crate

Generating all protobuf code in one place means:

- protobuf types are compiled once, not per module;
- cross-cutting conversions (dates, intervals, `Empty`, …) live in one spot;
- both server and client stubs are available everywhere they are needed.
