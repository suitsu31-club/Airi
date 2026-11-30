# `manage-tool`

Command-line administration tool for operating the application outside the
request path.

## Commands

Every command is idempotent and exits non-zero on failure. Connection
settings come from flags or the environment, with the same names as
`app-server`'s: `DATABASE_URL`, `REDIS_URL`, `IGGY_URL`, `IGGY_STREAM`.

| Command                         | Needs                        | Does                                                                                           |
|---------------------------------|------------------------------|------------------------------------------------------------------------------------------------|
| `migrate up`                    | `DATABASE_URL`               | Applies every pending migration in [`migrations/`](../../migrations) (embedded at build time). |
| `migrate down [--to VERSION]`   | `DATABASE_URL`               | Reverts the latest applied migration, or every one after `VERSION` (`0` reverts all).          |
| `migrate status`                | `DATABASE_URL`               | Lists each migration as applied or pending; fails on a changed, missing or half-applied one.   |
| `config seed`                   | `DATABASE_URL`               | Stores the default of every setting that has no stored value.                                  |
| `config get <key>`              | `DATABASE_URL`               | Prints one setting as JSON (its default while none is stored).                                 |
| `config set <key> <json>`       | `DATABASE_URL`, `REDIS_URL`  | Replaces one setting after decoding the JSON as its type, and drops its cached copy.           |
| `iggy provision`                | `IGGY_URL`, `IGGY_STREAM`    | Creates the stream and each module's main topics that are missing.                             |
| `permissions sync`              | `DATABASE_URL`, `REDIS_URL`  | Stores every declared permission, deletes undeclared ones, resets the built-in roles' defaults. |

A fresh deployment runs `migrate up`, `config seed`, `iggy provision` and
`permissions sync` before `app-server` starts. Config keys are
`@<module>/<name>`, e.g.
`@mailer/transport`. `config set` takes the whole value; fields with a
`#[serde(default)]` may be left out.

`iggy provision` creates each topic with the partition count its module
declares, which bounds how many consumer replicas (`CONSUMER_SHARDS`) work on
it. An existing topic is never repartitioned, since that would move existing
keys to other partitions; a count that differs from the declared one is
reported as a warning. wakuwaku creates the `retry_<topic>` topics itself when
a consumer starts.

## Adding a module

Each module lists its settings in `config::CONFIGS`
(`ConfigEntry::of::<MyConfig>()`), its topics in `events::TOPICS`
(`TopicSpec::of::<MyKey>(partitions)`) and the permissions it checks in
`permissions::PERMISSIONS` (`PermissionSpec::of::<MyPermission>()`). Add one
line for each list to [`src/modules.rs`](src/modules.rs).

## Why a separate binary

Keeping administrative actions out of [`app-server`](../app-server) means the
server image stays focused on serving traffic, while destructive or
infrequent operations live in a tool run deliberately by an operator (or a
deployment job). It reuses the same modules and entities, so commands share the
exact types and queries the server uses.
