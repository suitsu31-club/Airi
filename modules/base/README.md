# `base` — foundational module

`base` is the reference and shared module of the workspace. It serves two roles:

1. **Shared library.** It holds the entities, config primitives, utilities,
   and the shared `Error` type that more than one module needs, so feature
   modules depend on `base` instead of duplicating them.
2. **Template.** Its directory layout is the layout **every** module follows.
   To add a feature, copy this structure into a new `modules/<name>` crate.

## Layout

```
src/
├── lib.rs          # crate root: declares the modules below
├── error.rs        # the shared `Error` (→ tonic::Status, → Iggy HandleError)
├── config.rs       # strongly typed module configuration (DB-backed, Redis-cached)
├── utils/          # small, dependency-light helpers
├── entities/       # persistence layer
│   ├── db/         # PostgreSQL entities + compile-time-checked queries
│   └── redis/      # Redis collections + queries (rkyv-encoded bodies)
├── services/       # business logic (stateful Processors)
├── events/         # Apache Iggy events: partition keys + event types
├── hooks/          # background reactors: Iggy event handlers, cron, event loggers
└── rpc/            # gRPC service implementations (the transport edge)
```

## The `Processor` pattern

The whole stack is built on `kanau`'s `Processor` trait — *state + an async
function*:

```text
Processor = State + async fn(Input) -> Result<Output, Error>
```

A processor is a struct that owns its dependencies and implements
`Processor<Input>` once per operation. The same abstraction is used everywhere:

- **Entities** are query values (`wakuwaku::entity::Query` + `Execute`). A
  capability-typed `Db<PgSource, ReadOnly | ReadWrite>` or
  `RedisDb<ReadOnly | ReadWrite>` (`base::entities::redis`) handle
  runs them as a `Processor`, and refuses (at compile time) to run a write
  through a read-only handle.
- **Services** implement `Processor` on a service struct that owns its `Db`
  handles, the Iggy `Publisher`, and any collaborating services.
- **Hooks** implement `wakuwaku::iggy::EventHandler` to consume events from
  Iggy, or `Processor<CronTick>` + `wakuwaku::CronJob` for periodic work.

This keeps each unit small, individually testable, and trivially composable.

## Data flow

```
gRPC request ──► rpc ──► services ──► entities ──► PostgreSQL / Redis
                            │
                            └─► events ──► Iggy ──► hooks (this or another module)
```

## Dependency direction

- `rpc` depends on `services` (and `app_protobuf`).
- `services` depend on `entities`, `events`, and `config`.
- `entities`, `events`, `config`, and `utils` have no intra-module upward deps.
- Modules depend on each other in one direction only:

  ```
  connection → auth → membership → base
  connection → membership
  notification → connection, auth, membership, mailer
  mailer → base
  example (a module of your own) → notification, membership, base
  ```

  A module of your own may use any core module's `services` and `events`,
  and sends its notices through `notification`'s `Deliver<K>`; nothing a
  module depends on depends back on it.

See the module-level doc comments (`cargo doc --open -p base`) for copy-pasteable
examples in each layer, and `AGENTS.md` at the workspace root for the full
authoring guide.
