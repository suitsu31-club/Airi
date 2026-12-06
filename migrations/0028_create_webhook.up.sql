-- `connection` module: outbound lifecycle webhooks.

-- An external HTTP endpoint that receives the events it subscribed to,
-- signed under the Standard Webhooks scheme.
CREATE TABLE "connection"."webhook_endpoint" (
    -- UUID v7. The secret's encryption is bound to it.
    "id"               uuid PRIMARY KEY,
    "url"              text NOT NULL,
    -- XChaCha20-Poly1305 under `MAILER_SECRET_KEY`, with the ID as
    -- associated data. The plaintext is the whole `whsec_…` string.
    "secret_encrypted" bytea NOT NULL,
    -- The event types delivered to the endpoint, e.g. `member.created`.
    "event_types"      text[] NOT NULL,
    "enabled"          boolean NOT NULL DEFAULT true,
    -- When failing deliveries disabled the endpoint. NULL while it is
    -- enabled, and when an administrator disabled it.
    "disabled_at"      timestamp,
    "created_at"       timestamp NOT NULL DEFAULT (now() AT TIME ZONE 'UTC'),
    "updated_at"       timestamp NOT NULL DEFAULT (now() AT TIME ZONE 'UTC'),
    CONSTRAINT "webhook_endpoint_url_bounds" CHECK (octet_length("url") BETWEEN 1 AND 2048),
    CONSTRAINT "webhook_endpoint_event_types_bounds" CHECK (cardinality("event_types") BETWEEN 1 AND 32),
    CONSTRAINT "webhook_endpoint_disabled_at_only_when_disabled" CHECK ("disabled_at" IS NULL OR NOT "enabled")
);

-- One event's delivery to one endpoint: the outbox while it is pending, the
-- log once it is delivered or failed. Only the last attempt's outcome is kept.
CREATE TABLE "connection"."webhook_delivery" (
    "endpoint_id"     uuid NOT NULL REFERENCES "connection"."webhook_endpoint" ("id") ON DELETE CASCADE,
    -- UUID v7: the `webhook-id` header and the payload's `id`, shared by every
    -- endpoint's delivery of one event.
    "event_id"        uuid NOT NULL,
    "event_type"      text NOT NULL,
    -- The exact body that is signed and sent (text, so the bytes never change).
    "payload"         text NOT NULL,
    "status"          text NOT NULL DEFAULT 'pending',
    -- Attempts made so far.
    "attempts"        integer NOT NULL DEFAULT 0 CHECK ("attempts" >= 0),
    -- When the dispatcher tries next: the retry time, or the claim's lease
    -- while an attempt is in flight. Set exactly while pending.
    "next_attempt_at" timestamp,
    -- The last attempt's start; NULL before the first.
    "last_attempt_at" timestamp,
    -- The last attempt's HTTP status; NULL when no response came.
    "response_status" integer,
    -- The last attempt's duration; NULL before the first.
    "duration_ms"     integer,
    -- Why the last attempt failed; NULL when it succeeded or none was made.
    "error"           text,
    "created_at"      timestamp NOT NULL DEFAULT (now() AT TIME ZONE 'UTC'),
    PRIMARY KEY ("endpoint_id", "event_id"),
    CONSTRAINT "webhook_delivery_status" CHECK ("status" IN ('pending', 'delivered', 'failed')),
    CONSTRAINT "webhook_delivery_next_attempt_iff_pending" CHECK (("status" = 'pending') = ("next_attempt_at" IS NOT NULL)),
    CONSTRAINT "webhook_delivery_error_bounds" CHECK (char_length("error") BETWEEN 1 AND 500)
);

-- The dispatcher's scan for due deliveries.
CREATE INDEX "webhook_delivery_due" ON "connection"."webhook_delivery" ("next_attempt_at")
    WHERE "status" = 'pending';

-- The retention job's scan for old finished deliveries.
CREATE INDEX "webhook_delivery_finished_created_at" ON "connection"."webhook_delivery" ("created_at")
    WHERE "status" <> 'pending';
