# syntax=docker/dockerfile:1
#
# The SvelteKit dashboard on Bun's distroless glibc image. Build from the
# repository root:
#
#   docker build -f docker/dashboard.Dockerfile -t airi-dashboard .

ARG BUN_VERSION=1.4.4

FROM oven/bun:${BUN_VERSION} AS build
WORKDIR /src
# Manifests first, so a source change keeps the installed dependencies.
COPY package.json bun.lock ./
COPY --parents typescript/*/package.json ./
# The only install scripts are grpc-tools' protoc download and protobufjs'
# version check; the generated code is committed, so neither is needed.
RUN --mount=type=cache,target=/root/.bun/install/cache \
    bun install --frozen-lockfile --ignore-scripts
COPY typescript typescript
WORKDIR /src/typescript/dashboard
RUN bun --bun run build

# Debian 13 distroless with glibc. The build bundles every dependency, so
# `build/` is the whole app.
FROM oven/bun:${BUN_VERSION}-distroless
WORKDIR /app
COPY --from=build /src/typescript/dashboard/build ./
USER nonroot
ENV PORT=3000
EXPOSE 3000
CMD ["index.js"]
