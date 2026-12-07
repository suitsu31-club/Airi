# Add your own module

Code of your own goes in a new crate under `modules/`, beside Airi's core
modules and never inside them. [`modules/example`](../modules/example) is such
a module, kept small on purpose: copy it file by file, then
[remove it](#removing-the-example).

## What the example does

It gives each member a number when its account becomes active, tells the
member by email and in the inbox, and lets the member read it on a page of
the dashboard. An administrator holding `example.member_numbers.read` may
read anyone's.

| File | What it is |
|---|---|
| `migrations/9001_create_example_member_number.{up,down}.sql` | its table, keyed by member ID |
| `modules/example/src/entities/db/member_number.rs` | the row and its two queries |
| `modules/example/src/permissions.rs` | its permission |
| `modules/example/src/services/member_number.rs` | the service, and the guard its read takes |
| `modules/example/src/services/member_number_issued.rs` | its notification kind |
| `modules/example/templates/member_number_issued/` | the kind's email and inbox templates, per locale |
| `modules/example/askama.toml` | lets the email extend `notification`'s layout |
| `modules/example/src/hooks/member_number.rs` | the handler of the member lifecycle events |
| `proto/example/api/member_number.proto` | its API |
| `modules/example/src/rpc/api/member_number.rs` | the gRPC handler |
| `modules/example/tests/member_number.rs` | its database test |
| `typescript/dashboard/src/routes/(account)/account/member-number/` | its page |

## Steps

Each step names the example's file to copy. `<name>` is your module's name.

1. **Crate.** Copy `modules/example/Cargo.toml` and `src/lib.rs` to
   `modules/<name>`, and add `"modules/<name>"` to `members` in the root
   `Cargo.toml`. Keep the crate lints of `lib.rs`.
2. **Migration.** Add a pair to `migrations/`, numbered from `5001`: the
   versions `0001`–`4999` are Airi's, `5001`–`8999` are yours, and `9001`
   onwards are the example's. Copy `9001_create_example_member_number.up.sql`:
   a schema named after the module, and a foreign key to
   `"membership"."member"` with `ON DELETE CASCADE` for a member's personal
   data (`SET NULL` for something the member only produced). Check it with
   `scripts/check-migrations.sh`.
3. **Entity and queries.** Copy `src/entities/db/member_number.rs`: the row
   struct, and one `Query` + `Execute<PgSource>` per statement. A member
   column is `membership::entities::db::member::MemberId`.
4. **Permission.** Copy `src/permissions.rs`: one `permission!` per
   permission, each listed in `PERMISSIONS`. Names start with the module's
   name.
5. **Service and its guard.** Copy `src/services/member_number.rs`. An
   operation someone may be refused takes a guard
   (`Guard<Object, Predicate>`), and reads who it is about from the guard,
   never from a second argument. The rule shapes are in
   `membership::services::access`: `Allowed` (holds the permission),
   `SelfOr` (is the member, or holds it), `OrgOrGroup`, `OwnerOr`.
6. **Notification kind and templates.** Copy
   `src/services/member_number_issued.rs` and
   `templates/member_number_issued/`: one directory per locale with
   `email_subject.txt`, `email.html`, `inbox_title.txt` and `inbox_body.txt`.
   `KEY` starts with the module's name. Copy `askama.toml` as it is, so
   `email.html` can extend `layout/email.html` from `notification`.
7. **Hook.** Copy `src/hooks/member_number.rs`. Events are delivered at
   least once, so a handler does only things that are harmless to repeat.
   The member lifecycle events are in `membership::events::member`; the
   other topics are in `membership::events`, `auth::events` and
   `connection::events`.
8. **Proto and rpc.** Copy `proto/example/api/member_number.proto` to
   `proto/<name>/api/`, list it in `PROTOS` in `lib/app_protobuf/build.rs`,
   add its `pub mod <name>` block to `lib/app_protobuf/src/lib.rs`, and run
   `bun run generate:proto`. Then copy `src/rpc/api/member_number.rs`: read
   the caller, prove the guard, call the service.
9. **Register it in `app-server`**, under a `// <name>` comment, after the
   lines that are there:
   - `bin/app-server/Cargo.toml`: the dependency;
   - `src/worker/mod.rs`: the service at the top of `Services` and at the
     end of the chain in `services()`;
   - `src/worker/grpc.rs`: the gRPC service at the end of `api_router`;
   - `src/worker/consumer.rs`: the hook, in the chain of its event's topic.
     A topic has one consumer and one handler per event, so a second
     handler of an event joins the first through `Both`, as
     `IssueNumberWhenActive` joins `WebhookFanOut`. Put first the handler
     whose rerun is harmless.
10. **Register it in `manage-tool`**: the dependency in
    `bin/manage-tool/Cargo.toml`, and one line per list the module has in
    `src/modules.rs` (`PERMISSIONS`; `CONFIGS` and `TOPICS` when it has
    settings or publishes events).
11. **Dashboard page.** Copy
    `typescript/dashboard/src/routes/(account)/account/member-number/`, add
    its link to `account` in `src/lib/components/app-sidebar.svelte`, and its
    texts to `messages/en.json` and `messages/ja.json`.
12. **Offline query data.** Regenerate `.sqlx/` and commit it:

    ```sh
    docker compose -f compose.test.yaml up -d --wait
    docker compose -f compose.test.yaml exec -T postgres psql -U airi -d airi \
      -c 'DROP DATABASE IF EXISTS airi_sqlx WITH (FORCE)' -c 'CREATE DATABASE airi_sqlx'
    DATABASE_URL=postgres://airi:airi@127.0.0.1:15432/airi_sqlx \
      cargo sqlx migrate run --source migrations --no-dotenv
    SQLX_OFFLINE=false DATABASE_URL=postgres://airi:airi@127.0.0.1:15432/airi_sqlx \
      cargo sqlx prepare --workspace --no-dotenv -- --all-targets
    ```

13. **On each database:** `manage-tool migrate up`, then
    `manage-tool permissions sync`, which stores the new permission and
    gives it to its default role.
14. **Label.** `gh label create "M:<name>" --color 4cb782 --description "<Project> Module"`.

## What a module of your own may import

From the workspace: `app_protobuf`, `base`, `rebac`, and the core modules it
builds on. From a core module it names only:

- `services::*`: the operations, the guards and their rule shapes;
- `events::*`: the events to react to;
- the macros `notification::email_templates!` and
  `notification::inbox_templates!`;
- the key newtypes of the rows it references, such as
  `membership::entities::db::member::MemberId`.

Never a core module's `entities` queries, `hooks`, `rpc`, `config` or
`utils`, and never edit a core module to make room: those change upstream,
and every local edit is a merge conflict later
([`template.md`](template.md)). The example depends on `membership` and
`notification` only.

## Removing the example

One commit. Nothing else in the tree depends on the example.

1. On a database that applied its migration, revert it first, with a
   `manage-tool` built before the files are gone:

   ```sh
   manage-tool migrate down --to 9000
   ```

2. Delete its files:

   ```sh
   git rm -r modules/example proto/example \
     typescript/app-protobuf/src/generated/example \
     'typescript/dashboard/src/routes/(account)/account/member-number' \
     migrations/9001_create_example_member_number.up.sql \
     migrations/9001_create_example_member_number.down.sql
   ```

3. Undo each registration:
   - root `Cargo.toml`: the `"modules/example"` member;
   - `bin/app-server/Cargo.toml` and `bin/manage-tool/Cargo.toml`: the
     `example` dependency;
   - `bin/manage-tool/src/modules.rs`: the `example::permissions::PERMISSIONS`
     line;
   - `bin/app-server/src/worker/mod.rs`: the import, the `// example` entry
     of `Services`, and the `// example` call at the end of `services()`;
   - `bin/app-server/src/worker/grpc.rs`: the three imports and the
     `// example` call in `api_router`;
   - `bin/app-server/src/worker/consumer.rs`: the two imports, the sentence
     about `example` in the `membership_member` comment, and the two
     `compose_iggy_consumer` calls that name `IssueNumberWhenActive`, which
     go back to

     ```rust
     .iggy_consumer::<WebhookFanOut, MemberCreated, _>()
     .iggy_consumer::<WebhookFanOut, MemberActivated, _>()
     ```

   - `lib/app_protobuf/build.rs`: the `example/api/member_number.proto`
     line; `lib/app_protobuf/src/lib.rs`: the `pub mod example` block;
   - `typescript/dashboard/src/lib/components/app-sidebar.svelte`: the
     `member-number` link and the `IconId` import;
   - `typescript/dashboard/messages/en.json` and `ja.json`: the three
     `member_number_*` keys;
   - `README.md`: the `example` row of the Modules table.
4. `cargo check` (it updates `Cargo.lock`), regenerate `.sqlx/` (step 12
   above), and run `manage-tool permissions sync`, which deletes the
   permission no module declares any more.
5. Check that no code names it any more; this prints nothing. The guides
   and module READMEs still name the example's files as the place each seam
   is used; those links now lead nowhere in your clone, so read them
   upstream or drop the sentences:

   ```sh
   git grep -n -E 'example::|modules/example|proto/example|member[-_]number|MemberNumber' \
     -- bin lib Cargo.toml proto typescript ':!*.md'
   ```
