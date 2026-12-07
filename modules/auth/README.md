# `auth` — how a subject proves who it is

`auth` owns credentials and sessions: the sign-in flow and its policy
(enabled methods, second factor, limits on failed attempts), passkeys,
passwords, TOTP with recovery codes, mailed codes and links, accounts at
upstream providers, and service-account secrets. It authenticates every
gRPC call and mints the `rebac::Caller` handlers read, ends a member's
sessions when it is suspended or deleted, and records sign-ins, credential
changes and ended sessions in `base`'s audit log.

## Depends on / used by

`auth` depends on `membership` and `base`: it reads members through
`MembershipQueryService`, activates an invited member through
`MemberService`, and checks permissions through the `PermissionResolver`.
`connection` depends on it (sessions and authentication for its protocol
endpoints), and so does `notification` (its events become notices).
`membership` never calls `auth`.

```
connection → auth → membership → base
notification → auth
```

## Services

Most of `auth`'s services are called only by its own RPC handlers. Other
crates call these:

| Service         | What it is for                                                                                                                                                                                                 |
| --------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `Authenticator` | `Authenticate`: turn a bearer credential, a session token (`ses_…`) or a service-account secret (`svc_…`), into a `rebac::Caller`. `connection` uses it for the browser's session at its OIDC and SAML endpoints. |
| `SessionService` | Creates, resolves, lists and ends sessions. `connection` calls `KeepSessionAlive` (token exchange and refresh, forward-auth) and `EndCallerSession` (logout). `app-server` builds two of `auth`'s hooks from it: `MemberLifecycleHook`, and the cron job `ExpireSessionsJob`, which deletes the sessions that ran out and announces them. |
| `SignInService` | The flow that turns a visitor into a session. `manage-tool admin create` calls `IssueAdministratorEnrolmentLink`.                                                                                               |
| `UpstreamService` | Sign-in through an upstream provider; `app-server`'s `http` worker mounts its callback.                                                                                                                       |

`auth::services` also defines two guards for a member acting on itself:
`OwnGuard` (the caller acts on itself) and `SteppedUpGuard` (and
authenticated within `STEP_UP_MAX_AGE_SECS`, 300 seconds).

## Events

| Topic             | Event              | Type tag | Consumers                                                                 |
| ----------------- | ------------------ | -------- | ------------------------------------------------------------------------- |
| `auth_session`    | `SessionRevoked`   | `1`      | `connection` (`BackChannelLogoutHook`: sends back-channel logout tokens)  |
| `auth_sign_in`    | `IdentifierLocked` | `1`      | `notification` (`NotifySignInLocked`: tells the member)                   |
| `auth_credential` | `PasswordChanged`  | `1`      | `notification` (`NotifyPasswordChanged`: tells the member)                |
| `auth_email_code` | `EmailCodeIssued`  | `1`      | `notification` (`NotifyEmailCodeIssued`: mails the code and its link)     |

`SessionRevoked` carries the session, its member and a `RevocationReason`:
`ByMember`, `ByAdministrator`, `MemberSuspended`, `MemberDeleted`, `Expired`
or `PasswordChanged`.

`auth` also publishes its audit actions (`events/audit.rs`:
`auth.sign_in.succeeded`, `auth.sign_in.failed` and the rest) to `base`'s
`base_audit` topic as `AuditRecorded`; `base`'s `AuditLogger` writes them.

`auth` consumes `membership_member`'s `MemberSuspended` and `MemberDeleted`
(`MemberLifecycleHook`: ends the member's sessions).

## Permissions

| Name                                 | Scope        | Access | Default role    | Meaning                                                                                      |
| ------------------------------------ | ------------ | ------ | --------------- | -------------------------------------------------------------------------------------------- |
| `auth.sessions.read`                 | Organization | Read   | `IdentityAdmin` | Read any member's sessions.                                                                  |
| `auth.sessions.write`                | Organization | Write  | `IdentityAdmin` | End every session of any member.                                                             |
| `auth.service_account_secrets.read`  | Organization | Read   | `IdentityAdmin` | List a service account's secrets.                                                            |
| `auth.service_account_secrets.write` | Organization | Write  | `IdentityAdmin` | Issue, rotate and revoke a service account's secrets.                                        |
| `auth.upstream_providers.read`       | Organization | Read   | `IdentityAdmin` | List the upstream identity providers members sign in through, with their settings.           |
| `auth.upstream_providers.write`      | Organization | Write  | `IdentityAdmin` | Add, change, disable and delete upstream identity providers, and set their client secrets.   |
| `auth.audit_log.read`                | Organization | Read   | `IdentityAdmin` | Read the audit log of every module.                                                          |
| `auth.enrolment_links.write`         | Organization | Write  | `IdentityAdmin` | Issue an invited member a link to enrol its first credential.                                |
| `auth.settings.read`                 | Organization | Read   | `IdentityAdmin` | Read the sign-in policy and session lifetimes.                                               |
| `auth.settings.write`                | Organization | Write  | `IdentityAdmin` | Change the sign-in policy and session lifetimes.                                             |

## Configuration

| Key                 | Default                                                                                                                                                                         | Meaning                                                                                                                                                                                                 |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `@auth/session`     | `{"idle_lifetime_secs": 604800, "absolute_lifetime_secs": 2592000}`                                                                                                             | Seconds without a request after which a session ends, and seconds after sign-in at which it ends however active. An idle lifetime under 60 s behaves as 60 s.                                          |
| `@auth/policy`      | `permit_root_sign_in`: `true`; `methods`: every sign-in method; `require_second_factor`: `false`; `second_factor_roles`: `[]`                                                   | Whether a root holder may authenticate; the methods the sign-in flow offers, in the order the pages show them; whether every member needs a second factor; the roles whose holders need one regardless. |
| `@auth/fail_to_ban` | `{"enabled": true, "max_failures": 5, "find_time_secs": 600, "ban_time_secs": 900, "ip_max_attempts": 30, "ip_find_time_secs": 60, "notify_member": true, "notify_interval_secs": 86400}` | Failures that lock an identifier, the seconds over which it regains them and the seconds it stays locked; attempts one client address may make and the seconds over which it regains them; whether a lock tells the member, and the least seconds between two such notices. |
| `@auth/password`    | `{"min_length": 12, "memory_kib": 19456, "iterations": 2, "parallelism": 1}`                                                                                                    | The fewest characters of a new password (at most 256), and the Argon2id memory cost, passes and lanes. Changed parameters apply to a stored hash at its member's next sign-in.                         |
| `@auth/email_code`  | `{"max_attempts": 3, "max_requests": 5, "request_window_secs": 3600, "ip_max_requests": 20, "ip_request_window_secs": 3600}`                                                    | Tries one mailed code takes; codes one identifier may be sent and the seconds over which it regains them; the same for one client address.                                                             |
| `@auth/upstream`    | `{"redirect_uri": "http://localhost:8000/upstream/callback"}`                                                                                                                   | The redirection URI registered with every upstream provider: the public `http` listener's `/upstream/callback`. Its host must be the host of `@base/site_metadata`'s `web_origin`.                     |

In `@auth/fail_to_ban` and `@auth/email_code`, a count or duration of `0`
behaves as `1`. Codes are offered whatever `@mailer/transport` is: in
`mocked` mode none arrives, so remove `email_code` and `magic_link` from
`@auth/policy` `methods` until a transport delivers mail.

## Seams

- **The caller.** `AuthLayer` (`rpc/interceptor.rs`) wraps both gRPC
  listeners, authenticates `authorization: Bearer <credential>` and puts
  the `rebac::Caller` in the request extensions. A handler of your own
  reads it with `base::rpc::caller(&request)` and never sees the
  credential. On the `api` listener a call without a valid credential is
  `UNAUTHENTICATED`; on the `edge` listener a call without one passes with
  no caller. A module needs no dependency on `auth` for this:
  [`modules/example/src/rpc/api/member_number.rs`](../example/src/rpc/api/member_number.rs)
  reads the caller and proves its guard from it.
- **Acting on oneself.** `OwnGuard` and `SteppedUpGuard` are the guards for
  an operation a member performs on its own account, the second only
  shortly after authenticating. `modules/example` uses `membership`'s
  `SelfOr` shape instead.
- **Events.** A hook of your own on `auth_session`, `auth_sign_in`,
  `auth_credential` or `auth_email_code` joins the topic's existing
  consumer chain in `bin/app-server/src/worker/consumer.rs`: one consumer
  per topic. `modules/example` consumes no `auth` event.
