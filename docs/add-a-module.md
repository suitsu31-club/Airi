# Adding a module

Code of your own goes in a new crate under `modules/`, beside Airi's core
modules and never inside them. `modules/example` is such a module, kept
small on purpose: copy it piece by piece, then
[remove it](#removing-the-example). Its
[README](https://github.com/suitsu31-club/Airi/blob/main/modules/example/README.md)
lists its files.

## What the example does

It gives each member a number when its account becomes active, tells the
member by email and in the inbox, and lets the member read it on a page of
the dashboard. An administrator holding `example.member_numbers.read` may
read anyone's.

For that it has one of each piece a module usually has: a table keyed by
member ID, a permission, a service operation behind a permission guard, a
notification kind with its templates, a hook on the member lifecycle events,
an `api` gRPC service, a database test, and a page of the dashboard.

## Steps

`<name>` is your module's name. Each step copies the example's piece of the
same kind and renames it.

1. **Crate.** Copy the example's crate to `modules/<name>` and add it to the
   workspace members. Keep its crate-level lints.
2. **Migration.** Add an up and a down migration to `migrations/`, numbered
   from `5001` ([Migrations](template.md#migrations)). Put the tables in a
   PostgreSQL schema named after the module. A member's personal data
   references the member with `ON DELETE CASCADE`; something the member only
   produced, with `ON DELETE SET NULL`. Check the pair with
   `scripts/check-migrations.sh`.
3. **Entities.** One row type per table and one query per statement. A
   column that references a member uses `membership`'s member ID type.
4. **Permissions.** Declare each permission the module checks, and list it
   with the module's other permissions. Names start with the module's name.
5. **Services.** An operation someone may be refused takes a guard, and
   reads who it is about from the guard, never from a second argument.
   `membership` offers the rules a guard proves: the caller holds a
   permission; is the member or holds it; holds it across the organization
   or in the group; owns the object or holds it.
6. **Notification kind.** A kind whose key starts with the module's name,
   with email and inbox templates for every locale. Copy the example's
   template configuration as it is: it lets your email extend
   `notification`'s layout.
7. **Hook.** Events are delivered at least once, so a handler does only what
   is harmless to repeat. `membership`, `auth` and `connection` publish the
   lifecycle events; their READMEs list them.
8. **API.** Write its proto under `proto/<name>/api/`, register it with the
   Rust protobuf crate as the example's is, and run
   `bun run generate:proto`. The gRPC handler reads the caller, proves the
   guard, and calls the service.
9. **Registration.** Name the module in `app-server` and `manage-tool`
   wherever the example is named ([below](#finding-the-registrations)). A
   module with settings or event topics of its own lists them in
   `manage-tool` beside its permissions. A topic has one consumer, so a
   hook on an event that already has a handler joins that handler; put
   first the one whose rerun is harmless, as the example does.
10. **Dashboard page.** A page in the `(account)`, `(admin)` or `(sign-in)`
    route group, its link in the sidebar, and its texts in every locale.
11. **Offline query data.** Regenerate `.sqlx/`
    ([Build and test](build-and-test.md#offline-query-data)) and commit it.
12. **On each database:** `manage-tool migrate up`, then
    `manage-tool permissions sync`, which stores the new permission and
    gives it to its default role.
13. **Label.** `gh label create "M:<name>" --color 4cb782 --description "<Project> Module"`.

### Finding the registrations

Every place outside the example's own crate that names it is a place your
module is named too:

```sh
git grep -n -E 'example::|modules/example|proto/example|member[-_]number|MemberNumber|// example' \
  -- Cargo.toml bin lib typescript/dashboard ':!*.md'
```

Add your lines after the example's, under a `// <name>` comment where the
file has such comments ([Core code and your code](template.md#core-code-and-your-code)).

## What a module of your own may use

From the workspace: the protobuf crate, `base`, the permission library, and
the core modules it builds on. Of a core module it uses only:

- its services: the operations, the guards and the rules they prove;
- its events, to react to;
- `notification`'s template declarations, to give a kind its templates;
- the key types of the rows it references, such as the member ID.

Never a core module's queries, hooks, gRPC handlers, settings or utilities,
and never edit a core module to make room: those change upstream, and every
local edit is a merge conflict later ([Working from the template](template.md)).
The example uses `membership` and `notification` only.

## Removing the example

One commit. Nothing else in the tree depends on the example.

1. On a database that applied its migration, revert it first, with a
   `manage-tool` built before the files are gone:

   ```sh
   manage-tool migrate down --to 9000
   ```

2. Delete its crate, its proto and its migration:

   ```sh
   git rm -r modules/example proto/example migrations/9001_*
   ```

3. Remove what [the search](#finding-the-registrations) lists: each line
   that names the example, and its dashboard page. Where the example's hook
   was joined to another handler of the same event, leave that handler
   alone in its place. Drop the `example` row of the module table in the
   [introduction](introduction.md#modules).
4. Run `bun run generate:proto` (it drops the example's generated code),
   `cargo check` (it updates `Cargo.lock`), regenerate `.sqlx/`
   ([Build and test](build-and-test.md#offline-query-data)), and run
   `manage-tool permissions sync`, which deletes the permission no module
   declares any more.
5. The search prints nothing now. Guides and module READMEs still point to
   the example as the place each seam is used; read those upstream, or drop
   the sentences.
