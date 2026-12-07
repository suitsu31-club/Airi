# `mailer` — outbound mail

`mailer` owns outbound email: the SMTP senders an operator configures, with
their credentials encrypted at rest, and every message accepted for
delivery. `SendEmail` stores a message and queues it; the transport hook
hands each queued message to its sender's relay, and jobs fail the messages
left queued and delete old bodies. `mailer` is a common module, not an Airi
one: it knows nothing about members.

## Depends on / used by

`mailer` depends on `base` only. `notification` depends on it: its email
channel sends through `SendEmail`, and its RPC layer exposes sender
management to administrators. No other module calls `mailer`.

```
notification → mailer → base
```

## Services

| Service               | What it is for                                                                                                                                                                                       |
| --------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `MailerService`       | `SendEmail`: store one message to one recipient and publish `EmailQueued`. The caller first proves its sender is an `ActiveSender` (it exists and is enabled). A repeated request (same `requested_at`, sender, recipient and message) returns the message stored the first time. |
| `MailerManageService` | Sender management for operators: `GetTransport`, `SetTransportMode`, `CreateSender`, `UpdateSender`, `SetSenderEnabled`, `SetSenderLogin`, `FindSender`. Operator-typed values arrive proven (`ValidSenderSettings`, `ValidSmtpLogin`). |
| `MailDeliveryService` | Feature `delivery`. `DeliverMail` hands one queued message to its sender's SMTP relay, or only marks it sent in `mocked` mode; `TestTransport` sends a test message through a sender and stores nothing. |

`notification` is the only caller of all three
(`modules/notification/src/services/email.rs` and `services/mail.rs`).
`MailerManageService` takes no permission proof: its caller guards it.

## Events

| Topic             | Event         | Type tag | Consumers                                                        |
| ----------------- | ------------- | -------- | ---------------------------------------------------------------- |
| `mailer_outbound` | `EmailQueued` | `1`      | `mailer` (`DeliverQueuedMail`: hands the message to the transport) |
| `mailer_delivery` | `EmailSent`   | `1`      | none yet; for modules that track delivery                        |

`EmailQueued` is internal and carries only the mail ID: recipients and
bodies, which may contain sign-in links, stay in PostgreSQL. `EmailSent` is
public and is published after a message is marked sent. Delivery is at
least once on both topics.

## Permissions

None. `mailer` has no RPC services of its own; the RPCs that manage senders
and read mail are `notification`'s, guarded by `notification.mail.read` and
`notification.mail.write`.

## Configuration

| Key                 | Default                                                                         | Meaning                                                                                                                                                                                                              |
| ------------------- | ------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `@mailer/transport` | `{"mode": "mocked", "stale_after_secs": 3600, "delete_mail_older_than": 2592000}` | `mode`: `mocked` marks queued messages sent without delivering them; `smtp` delivers them. `stale_after_secs`: a message still queued this long after it was last queued or attempted is marked failed. `delete_mail_older_than`: seconds after which the retention job deletes a message's body, unless it is still queued. |

The environment variable `MAILER_SECRET_KEY` holds the key every SMTP
credential is encrypted with: 32 bytes in standard base64. While it is
unset or empty, an install without SMTP credentials runs without it.
`app-server` encrypts `auth`'s upstream client secrets and `connection`'s
webhook secrets with the same key: one key for every secret at rest.

## Seams

- **Sending mail to a member.** A module of your own does not call
  `SendEmail`. It defines a notification kind and delivers it through
  `notification`'s `Deliver<K>`, which picks the recipient's addresses and
  locale, deduplicates, and sends through `mailer`.
  [`modules/example/src/services/member_number_issued.rs`](../example/src/services/member_number_issued.rs)
  is such a kind, and
  [`modules/example/src/hooks/member_number.rs`](../example/src/hooks/member_number.rs)
  delivers it.
- **Sending other mail.** Mail that is not a notice to a subject goes
  through `MailerService`: prove `ActiveSender` for the sender's name, then
  process `SendEmail`. `modules/example` does not use this seam.
- **Following delivery.** Consume `EmailSent` on `mailer_delivery`; its
  `mail_id` is the ID `SendEmail` returned.
- **`MAILER_SECRET_KEY`.** `mailer::utils::secret_key::secret_key_from_env`
  reads the key. `app-server` reads it once and passes it to each service
  that encrypts a secret at rest.
