# `notification` — one pipe for every message to a person

Modules that have something to tell someone don't call `notification`. They
publish their own events, as they do for every state change, and
`notification`'s hooks decide which events become notices, for whom, and on
which channels. Email is the only channel today.

`notification` is an Airi module, not a common one: it depends on `base`,
`mailer` and `membership`, and on every module whose events it turns into
notices. Nothing it depends on calls back into it.

## How a notice flows

```
module publishes its event
  └─► notification hook: event → kind + recipients (rebac::Subject)
        └─► Deliver<K> on NotificationService<Channels>
              for each recipient (looked up in membership: locale, name, addresses)
                select channels: the kind's default channels, except where the
                  recipient chose otherwise for the kind's category (mandatory
                  kinds ignore the choices)
                for each selected channel that app-server registers:
                  1. insert a notification.delivery row under the delivery key,
                     or get the existing one; stop if it is done or skipped
                  2. if the row has no message: render it and store it in the row
                  3. hand the stored message to the channel, mark the row
                     done (or skipped: nowhere to deliver)
```

The **delivery key** is
`BLAKE3(derive_key "Airi notification.delivery v1", kind, identity, subject, channel)`.
It covers what makes the notice unique (the kind and the fields of its source
event that identify one occurrence), the recipient and the channel. It never
covers the rendered content: the recipient's locale, name and addresses and the
templates may change between retries. Because the message is stored before
it is sent, a retry after the channel succeeded resends the same bytes and the
channel's own deduplication holds (`mailer` keys a message on its content and
the delivery's `created_at`).

A recipient that no longer exists, or is deleted, gets nothing. Email goes to
the kind's own address if it names one, otherwise to the member's notification
address, or to every verified address when none is chosen.

## Preferences

A recipient turns each channel on or off per category of kinds
(`Category`: `security`, `membership`, `administration`), through the
`app.notification.api.PreferenceService` RPC, on their own preferences only.
A choice is a `notification.preference` row; without one, each kind of the
category goes out on its own `DEFAULT_CHANNELS`. A choice can also turn on a
channel a kind doesn't default to. Kinds marked `MANDATORY` ignore the
choices.

The categories are fixed in `notification`: a kind defined in a downstream
module picks one of them. Adding a category is a variant of `Category` plus a
migration widening the `notification.preference.category` check. There are
no site-wide settings: every row belongs to one recipient.

## Adding a kind for a core module's event

1. **The kind.** Put a type in `src/services/kinds/<name>.rs` holding what
   the templates need from the event:

   ```rust
   pub struct MembershipExpiring { pub membership_id: Uuid, pub valid_until: i64, pub group_name: String }

   impl NotificationKind for MembershipExpiring {
       const KEY: &'static str = "membership.expiring"; // never changes
       const CATEGORY: Category = Category::Membership;
       const MANDATORY: bool = false;
       const DEFAULT_CHANNELS: &'static [ChannelKey] = &[EMAIL];

       fn identity(&self, identity: &mut Identity) {
           // An extended window gets a new notice.
           identity.push_uuid(self.membership_id).push_i64(self.valid_until);
       }
   }

   crate::email_templates!(MembershipExpiring {
       En => ("membership_expiring/en/email_subject.txt", "membership_expiring/en/email.html"),
       Ja => ("membership_expiring/ja/email_subject.txt", "membership_expiring/ja/email.html"),
   });

   impl EmailKind for MembershipExpiring {}
   ```

   Override `EmailKind::email_address` to send to an address the event
   carries (an invitation, a contact-address verification); it is used even
   when unverified.

2. **The templates**, in `templates/<name>/<locale>/`:
   `email_subject.txt` (plain text) and `email.html`, which extends the
   layout:

   ```html
   {% extends "layout/email.html" %}
   {% block content %}<p>{{ kind.group_name }} …</p>{% endblock %}
   ```

   Templates see the kind as `kind` and the `RenderContext` as `cx`
   (`cx.locale`, `cx.site_name`, `cx.recipient_name`). HTML is escaped by
   default. A missing template, a misspelled field or a missing locale
   fails the build.

3. **The hook**, in `src/hooks/<name>.rs`, generic over the channel set:

   ```rust
   pub struct NotifyMembershipExpiring<S> { notifier: NotificationService<S> }

   impl<S: Clone> ServiceCreation for NotifyMembershipExpiring<S> {
       type Dep = NotificationService<S>;
       fn create_service(notifier: Self::Dep) -> Self { Self { notifier } }
   }

   impl<S: ChannelSet<MembershipExpiring>> EventHandler<MembershipExpiringEvent>
       for NotifyMembershipExpiring<S>
   {
       const MAX_BATCH: NonZeroUsize = NonZeroUsize::MIN;

       async fn handle(&self, run: &[MembershipExpiringEvent]) -> Result<(), HandleError> {
           for event in run {
               self.notifier
                   .process(Deliver { kind: /* from event */, recipients: vec![/* subjects */] })
                   .await?;
           }
           Ok(())
       }
   }
   ```

   Delivery is at least once, and `Deliver` is idempotent, so the handler
   needs nothing more.

4. **Register the hook** in `bin/app-server/src/worker/consumer.rs`, in the
   `iggy_consumer` chain of the source event's topic, as
   `NotifyMembershipExpiring<Channels>`.

`sign_in_locked` (kind, templates and hook) is the one to copy.

## Adding a kind in a downstream module

A module `notification` doesn't depend on (e.g. `modules/example`) does the
same in its own crate. It depends on `notification` and on
`askama = { workspace = true }`, keeps its templates in its own `templates/`
directory, uses its own module name in `KEY`, and calls `Deliver` from its own
hook. Nothing in `notification` changes.

## Adding a channel

1. Define the channel: a `Clone` struct implementing `Channel` (a stable
   `KEY` and the `Message` type a kind renders to, stored as JSON) and
   `Processor<ChannelDelivery<Message>, Output = ChannelOutcome, Error = base::Error>`.
   Return `ChannelOutcome::Skipped` when there is nowhere to deliver.
2. Give every kind `Render<YourChannel>`. The pattern email uses is a
   per-channel kind trait (`EmailKind`) with a blanket
   `impl<K: YourKind> Render<YourChannel> for K`.
3. Add it to `Channels` in `bin/app-server/src/worker/mod.rs`
   (`(EmailChannel, YourChannel)`; up to four), and register the channel in
   `services()` before `NotificationService`.
4. List its key in the `DEFAULT_CHANNELS` of the kinds that use it.

## Adding a locale

1. Add a variant to `Locale` (`src/utils/locale.rs`), its tag in `tag()`, and
   an entry in `Locale::ALL`.
2. Add the templates of every kind in `templates/<kind>/<tag>/`, and one arm
   per kind in its `email_templates!` call. The build fails until every kind
   has them.

A recipient's locale is used when templates exist for it, or for its
language subtag (`ja-JP` → `ja`); otherwise the site default
(`@base/site_metadata` `default_locale`), and then English.

## Restyling the email layout

Every email body extends `templates/layout/email.html`. Edit it to change the
header, colours or footer. Use inline `style` attributes only: many email
clients drop `<style>` blocks.

## Configuration

| Key                       | Default                               | Meaning                                                                                                  |
| ------------------------- | ------------------------------------- | -------------------------------------------------------------------------------------------------------- |
| `@notification/email`     | `{"sender": null}`                    | The `mailer` SMTP sender notices go out as. `null`: `mailer` stores each message as sent and never delivers it. |
| `@notification/delivery`  | `{"delete_message_older_than": 2592000}` | Seconds after which the retention job deletes the stored message of a finished delivery.               |

Set the sender once it exists in `mailer`:

```sh
manage-tool config set @notification/email '{"sender": "noreply"}'
```

## Notices

| Kind                              | Source event                        | Recipient                                        | Mandatory |
| --------------------------------- | ----------------------------------- | ------------------------------------------------ | --------- |
| `auth.sign_in_locked`             | `auth`'s `IdentifierLocked`         | the member                                       | yes       |
| `membership.invitation`           | `membership`'s `InvitationIssued`   | the invited member, at the invitation's address  | yes       |
| `membership.membership_expiring`  | `membership`'s `MembershipExpiring` | the member whose membership ends                 | no        |
| `membership.grant_expiring`       | `membership`'s `GrantExpiring`      | the member holding the grant; none for a group   | no        |

Whether a lockout tells the member at all, and how often, is `auth`'s
setting (`@auth/fail_to_ban`: `notify_member`, `notify_interval_secs`).
How many days before a membership or grant ends its holder is told is
`membership`'s (`@membership/lifecycle`: `expiry_notice_days`, `0` for
never).

`templates/test_notice/` is a fixture of the unit tests, not a kind.
