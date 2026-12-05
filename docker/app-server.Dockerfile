# syntax=docker/dockerfile:1
#
# app-server, with manage-tool beside it, on distroless glibc. Build from the
# repository root:
#
#   docker build -f docker/app-server.Dockerfile -t airi-app-server .
#
# The image runs app-server; run manage-tool by naming it:
#
#   docker run --rm -e DATABASE_URL=... airi-app-server manage-tool migrate up

# Keep in step with rust-toolchain.toml.
ARG RUST_VERSION=1.100

# The builder's Debian release must match the runtime's (trixie = debian13):
# the binaries link against its glibc.
FROM rust:${RUST_VERSION}-slim-trixie AS build
# tonic-prost-build runs protoc; libprotobuf-dev has the well-known types.
RUN apt-get update \
 && apt-get install -y --no-install-recommends protobuf-compiler libprotobuf-dev \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
# The query! macros check against the committed .sqlx/ data, not a database.
ENV SQLX_OFFLINE=true
# target/ is a cache mount, so the binaries are copied out in the same step.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked --bin app-server --bin manage-tool \
 && install -D -t /out target/release/app-server target/release/manage-tool

# glibc, libgcc and CA certificates; runs as uid 65532.
FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /out/ /usr/local/bin/
# gRPC api, gRPC edge, public HTTP, health probes.
EXPOSE 50051 50052 8000 8080
CMD ["app-server"]
