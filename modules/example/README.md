# `example`

A worked example of a module of your own. It gives each member a number when
its account becomes active, tells the member, and lets the member read it. It
is here to be copied and then removed:
[`docs/add-a-module.md`](../../docs/add-a-module.md) walks through it step by
step and says how to remove it.

It depends on `base`, `membership` and `notification`, and nothing depends on
it.

| File | What it is |
|---|---|
| `src/entities/db/member_number.rs` | the `example.member_number` row and its queries (`migrations/9001_…`) |
| `src/permissions.rs` | `example.member_numbers.read` |
| `src/services/member_number.rs` | `MemberNumberService`: `IssueNumber`, and `GetNumber` behind its guard |
| `src/services/member_number_issued.rs` | the notification kind `example.member_number_issued` |
| `templates/member_number_issued/` | the kind's email and inbox templates, in `en` and `ja` |
| `askama.toml` | adds `notification`'s templates, so the email extends its layout |
| `src/hooks/member_number.rs` | `IssueNumberWhenActive`: handles `MemberCreated` and `MemberActivated` |
| `src/rpc/api/member_number.rs` | `app.example.api.MemberNumberService` (`proto/example/api/member_number.proto`) |
| `tests/member_number.rs` | a member gets one number, however often it is issued |

Its page is `typescript/dashboard/src/routes/(account)/account/member-number/`.
