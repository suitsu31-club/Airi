# `membership` — the directory and access control

`membership` owns who exists and what they may do: members and service
accounts (both subjects) with their lifecycle, from invitation through
suspension and a restorable deletion to the purge; individual and public
invitations; groups, a forest at most 7 levels deep; join requests; roles
and their grants to subjects and groups, each with an optional validity
window; and the access rules of resources other modules own. It also owns
the `PermissionResolver`, the `rebac::Resolver` every module's permission
checks go through.

## Depends on / used by

`membership` depends on `base` only. Every other Airi module depends on it:
`auth`, `connection` and `notification`, and a module of your own such as
`modules/example`. It calls none of them back; what they need to know, it
publishes as events.

```
connection → auth → membership → base
connection → membership
notification → membership
example → membership
```

## Services

Most services of `membership` are guarded operations behind its own RPC
handlers. Other crates call these:

| Service                  | What it is for                                                                                                                                                                                                                         |
| ------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `PermissionResolver`     | The context of every permission proof: `base::rpc::guard(&resolver, caller, object)`. Effective permissions are cached in Redis and dropped after each write that can change them.                                                    |
| `services::access`       | Not a service: the objects a guard is about (`MemberObject`, `ServiceAccountObject`, `SubjectObject`, `GroupObject`, `ResourceObject`, …) and the rule shapes it takes (`Guard`, `Allowed`, `SelfOr`, `OrgOrGroup`, `OwnerOr`).          |
| `MembershipQueryService` | Unguarded reads of the directory for other modules' services and hooks: `FindRecipient`, `FindSignInMember`, `FindContactAddress`, `FindMemberNames`, `FindClaimSubject`, `HoldsAnyRole`, `RolesExist`, `FindJoinRequestApprovers`, `FindOrganizationPermissionHolders`. Never call it on a caller's behalf. |
| `ResourceAccessService`  | Internal only, for the module that owns a resource: `CreateAccessRule`, `DeleteAccessRule`, and `CheckAccess` / `CheckServiceAccountAccess` (whether a member or a service account may use it now). `connection` uses it for applications. |
| `MemberService`          | `auth` calls `ActivateMember` when an invited member enrols its first credential, and `MarkContactAddressVerified` when a mailed code verifies an address.                                                                             |
| `services::page`         | `PageRequest` and `Page<T>`: keyset pagination shared by list operations, newest first, by ID.                                                                                                                                          |
| `services::authz_cache`  | `MembershipDb`, the handle `membership`'s writes run through: every write that can change a check or access result is a transaction flow reporting what it touched, and the cache entries of those subjects, groups and resources are dropped after the transaction ends. `committed` takes the result of running such a flow. Outside `membership`, `auth` and `connection` services import `committed`, and `app-server` and `manage-tool` build `MembershipDb` and pass it to `membership`'s services and jobs. |
| `BootstrapService`       | `CreateAdministrator`, for `manage-tool admin create`.                                                                                                                                                                                  |
| `PermissionSyncService`  | `SyncPermissions`, for `manage-tool permissions sync`: writes every module's `PERMISSIONS` to `membership.permission` and gives each to its default built-in roles.                                                                    |

## Events

One topic per thing whose events must stay in order. Services publish after
the transaction that made the change committed. Times are Unix
milliseconds.

| Topic                        | Event                     | Type tag | Consumers                                                                          |
| ---------------------------- | ------------------------- | -------- | ---------------------------------------------------------------------------------- |
| `membership_member`          | `MemberCreated`           | `1`      | `example` (`IssueNumberWhenActive`), then `connection` (`WebhookFanOut`: `member.created`) |
| `membership_member`          | `MemberActivated`         | `2`      | `example` (`IssueNumberWhenActive`), then `connection` (`WebhookFanOut`: `member.activated`) |
| `membership_member`          | `MemberUpdated`           | `3`      | `connection` (`WebhookFanOut`: `member.updated`)                                   |
| `membership_member`          | `MemberSuspended`         | `4`      | `auth` (ends the member's sessions), then `connection` (`WebhookFanOut`: `member.suspended`) |
| `membership_member`          | `MemberReinstated`        | `5`      | `connection` (`WebhookFanOut`: `member.reinstated`)                                |
| `membership_member`          | `MemberDeleted`           | `6`      | `auth` (ends the member's sessions), then `connection` (`WebhookFanOut`: `member.deleted`) |
| `membership_member`          | `MemberRestored`          | `7`      | `connection` (`WebhookFanOut`: `member.restored`)                                  |
| `membership_member`          | `MemberPurged`            | `8`      | `connection` (`WebhookFanOut`: `member.purged`)                                    |
| `membership_service_account` | `ServiceAccountCreated`   | `1`      | none yet                                                                           |
| `membership_service_account` | `ServiceAccountUpdated`   | `2`      | none yet                                                                           |
| `membership_service_account` | `ServiceAccountSuspended` | `3`      | none (`auth` rejects its secrets while it is not active)                           |
| `membership_service_account` | `ServiceAccountReinstated` | `4`     | none yet                                                                           |
| `membership_service_account` | `ServiceAccountDeleted`   | `5`      | none yet                                                                           |
| `membership_service_account` | `ServiceAccountRestored`  | `6`      | none yet                                                                           |
| `membership_service_account` | `ServiceAccountPurged`    | `7`      | none yet                                                                           |
| `membership_group`           | `GroupCreated`            | `1`      | none yet                                                                           |
| `membership_group`           | `GroupUpdated`            | `2`      | none yet                                                                           |
| `membership_group`           | `GroupMoved`              | `3`      | none yet                                                                           |
| `membership_group`           | `GroupDeleted`            | `4`      | none yet                                                                           |
| `membership_group`           | `GroupMemberAdded`        | `5`      | `connection` (`WebhookFanOut`: `group_member.added`)                               |
| `membership_group`           | `GroupMembershipChanged`  | `6`      | `connection` (`WebhookFanOut`: `group_member.changed`)                             |
| `membership_group`           | `GroupMemberRemoved`      | `7`      | `connection` (`WebhookFanOut`: `group_member.removed`)                             |
| `membership_group`           | `MembershipExpiring`      | `8`      | `notification` (`NotifyMembershipExpiring`)                                        |
| `membership_group`           | `JoinRequestSubmitted`    | `9`      | `notification` (`NotifyJoinRequestSubmitted`)                                      |
| `membership_group`           | `JoinRequestDecided`      | `10`     | `notification` (`NotifyJoinRequestDecided`)                                        |
| `membership_grant`           | `GrantAdded`              | `1`      | `connection` (`WebhookFanOut`: `grant.added`)                                      |
| `membership_grant`           | `GrantChanged`            | `2`      | `connection` (`WebhookFanOut`: `grant.changed`)                                    |
| `membership_grant`           | `GrantRemoved`            | `3`      | `connection` (`WebhookFanOut`: `grant.removed`)                                    |
| `membership_grant`           | `GrantExpiring`           | `4`      | `notification` (`NotifyGrantExpiring`)                                             |
| `membership_invitation`      | `InvitationIssued`        | `1`      | `notification` (`NotifyInvitationIssued`: mails the invitation)                    |

`MemberCreated` says whether the member was created `invited`; an invited
member becomes active with `MemberActivated`. `MemberDeleted` leaves the
member restorable until its `purge_after_unix_ms`; `MemberPurged` says the
row is gone, and consumers delete what they keep for the member.

## Permissions

| Name                                 | Scope        | Access | Default role      | Meaning                                                                                              |
| ------------------------------------ | ------------ | ------ | ----------------- | ---------------------------------------------------------------------------------------------------- |
| `membership.members.read`            | Organization | Read   | `IdentityAdmin`   | Read any member's profile and list members.                                                          |
| `membership.members.write`           | Organization | Write  | `IdentityAdmin`   | Create, edit, suspend, delete and restore members, and manage their contact addresses.               |
| `membership.members.change_username` | Organization | Write  | `IdentityAdmin`   | Change any member's username.                                                                        |
| `membership.service_accounts.read`   | Organization | Read   | `IdentityAdmin`   | Read and list service accounts.                                                                      |
| `membership.service_accounts.write`  | Organization | Write  | `IdentityAdmin`   | Create, edit, suspend, delete and restore service accounts.                                          |
| `membership.groups.read`             | Organization | Read   | `IdentityAdmin`   | Read every group, its members, and anyone's groups.                                                  |
| `membership.groups.write`            | Organization | Write  | `IdentityAdmin`   | Create, edit, move and delete any group, and manage its members.                                     |
| `membership.roles.read`              | Organization | Read   | `IdentityAdmin`   | Read roles, permissions, grants and anyone's effective permissions.                                  |
| `membership.roles.write`             | Organization | Write  | `IdentityAdmin`   | Create, edit and delete custom roles.                                                                |
| `membership.grants.write`            | Organization | Write  | `IdentityAdmin`   | Grant and revoke any role except root and secret, anywhere.                                          |
| `membership.group.read`              | Group        | Read   | `GroupMaintainer` | Read a group and its members, and the groups under it.                                               |
| `membership.group.write`             | Group        | Write  | `GroupMaintainer` | Edit a group, and create, move and delete the groups under it.                                       |
| `membership.group.members.write`     | Group        | Write  | `GroupMaintainer` | Add and remove members of a group and of the groups under it.                                        |
| `membership.group.grants.write`      | Group        | Write  | `GroupMaintainer` | Grant group roles in a group and the groups under it, within the granter's own permissions there.    |
| `membership.access_rules.read`       | Organization | Read   | `IdentityAdmin`   | Read who may use any resource, such as an application.                                               |
| `membership.access_rules.write`      | Organization | Write  | `IdentityAdmin`   | Change who may use any resource, such as an application.                                             |
| `membership.site.read`               | Organization | Read   | `IdentityAdmin`   | Read the site's settings: its name, description, registration mode, default locale and web origin.   |
| `membership.site.write`              | Organization | Write  | `IdentityAdmin`   | Change the site's settings, including the origin the web frontend is served from.                    |

## Configuration

| Key                        | Default                                                                                         | Meaning                                                                                                                                                                                                 |
| -------------------------- | ----------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `@membership/lifecycle`    | `{"purge_after_days": 30, "expiry_notice_days": 7}`                                             | Days a deleted member or service account stays restorable before the purge job deletes it for good; days before a membership or grant window closes that its holder is told (`0` tells no one).         |
| `@membership/invitation`   | `{"enrolment_hours": 24, "max_attempts": 30, "find_time_secs": 600}`                            | Hours a member an invitation created has to finish enrolment before the purge job deletes it; attempts one client address may make on invitation tokens, and the seconds over which it regains them.   |
| `@membership/join_request` | `{"expire_after_days": 14, "keep_closed_days": 90, "max_submissions": 10, "find_time_secs": 86400}` | Days a pending request waits for an approver; days a closed request is kept; submissions one member may make, and the seconds over which it regains them.                                           |

In `@membership/invitation` and `@membership/join_request`, a count or
duration of `0` behaves as `1`.

## Seams

A module of your own builds on `membership` in three places.
[`docs/add-a-module.md`](../../docs/add-a-module.md) walks through each
with `modules/example`.

- **Lifecycle events.** A hook consumes the events above and joins the
  topic's existing consumer chain in
  `bin/app-server/src/worker/consumer.rs`: one consumer per topic, combined
  with `base::hooks::Both`. Delivery is at least once, so the hook is
  idempotent.
  [`modules/example/src/hooks/member_number.rs`](../example/src/hooks/member_number.rs)
  handles `MemberCreated` (members created active) and `MemberActivated`.
- **Tables keyed by member ID.** A table of your own holds a `member_id`
  with a foreign key to `"membership"."member" ("id")` and
  `ON DELETE CASCADE`, so the member's data goes when the member is purged;
  its entity uses the key newtype
  `membership::entities::db::member::MemberId`.
  [`migrations/9001_create_example_member_number.up.sql`](../../migrations/9001_create_example_member_number.up.sql)
  and
  [`modules/example/src/entities/db/member_number.rs`](../example/src/entities/db/member_number.rs)
  are that table and its entity.
- **Guards.** A permission of your own is a unit type in your module's
  `permissions.rs`
  ([`modules/example/src/permissions.rs`](../example/src/permissions.rs)).
  A service operation takes a `Guard<Object, Shape>` built from
  `services::access`: `Allowed<P, O>` (the caller holds `P`), `SelfOr<P, O>`
  (the object is the caller, or the caller holds `P`), `OrgOrGroup<Po, Pg, O>`
  or `OwnerOr<P, O>`. The handler proves it with `base::rpc::guard` and the
  `PermissionResolver`; the service reads the subject from the proof.
  [`modules/example/src/services/member_number.rs`](../example/src/services/member_number.rs)
  declares `Guard<MemberObject, SelfOr<ReadMemberNumbers, MemberObject>>`,
  and
  [`modules/example/src/rpc/api/member_number.rs`](../example/src/rpc/api/member_number.rs)
  proves it.

A resource of your own that members are admitted to (as `connection`'s
applications are) gets an access rule through `ResourceAccessService`.
`modules/example` does not use this seam.
