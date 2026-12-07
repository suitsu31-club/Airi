-- `example` module: the number each member is given when its account
-- becomes active. Goes with the module (docs/add-a-module.md).
CREATE SCHEMA IF NOT EXISTS "example";

-- One row per member that was given a number.
CREATE TABLE "example"."member_number" (
    -- The member's personal data: goes when the member is purged.
    "member_id" uuid      PRIMARY KEY
        REFERENCES "membership"."member" ("id") ON DELETE CASCADE,
    -- Unique and increasing, not gapless: a retried issue skips one.
    "number"    bigint    NOT NULL GENERATED ALWAYS AS IDENTITY UNIQUE,
    -- UTC.
    "issued_at" timestamp NOT NULL DEFAULT (now() AT TIME ZONE 'UTC')
);
