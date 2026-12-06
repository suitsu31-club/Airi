-- `connection` module: what the token endpoint issued. A grant is one
-- authorization code an application redeemed (bound to the member's session:
-- ending the session deletes it) or one client_credentials request of a
-- service account. Its access and refresh tokens are deleted with it.
CREATE TABLE "connection"."token_grant" (
    -- UUID v7: the authorization code's grant ID, or generated for a service account.
    "id"                 uuid      PRIMARY KEY,
    -- The tokens' audience (`aud`); for a member's grant also the client that redeemed the code.
    "application_id"     uuid      NOT NULL
        REFERENCES "connection"."application" ("id") ON DELETE CASCADE,
    -- Set for a member's grant, NULL for a service account's.
    "member_id"          uuid
        REFERENCES "membership"."member" ("id") ON DELETE CASCADE,
    -- The member's session the grant is bound to; NULL for a service account's.
    "session_id"         uuid,
    -- Set for a service account's grant, NULL for a member's.
    "service_account_id" uuid
        REFERENCES "membership"."service_account" ("id") ON DELETE CASCADE,
    -- Sorted and deduplicated; empty for a service account.
    "scopes"             text[]    NOT NULL,
    -- When and how the member authenticated (method names of `auth`); NULL for a service account.
    "auth_time"          timestamp,
    "auth_methods"       text[],
    "created_at"         timestamp NOT NULL DEFAULT (now() AT TIME ZONE 'UTC'),
    -- When its last token expires; the cleanup job deletes it after.
    "expires_at"         timestamp NOT NULL,
    CONSTRAINT "token_grant_session" FOREIGN KEY ("session_id")
        REFERENCES "auth"."session" ("id") ON DELETE CASCADE,
    CONSTRAINT "token_grant_holder" CHECK (
        ("member_id" IS NOT NULL AND "session_id" IS NOT NULL AND "auth_time" IS NOT NULL
            AND "auth_methods" IS NOT NULL AND "service_account_id" IS NULL)
        OR ("service_account_id" IS NOT NULL AND "member_id" IS NULL AND "session_id" IS NULL
            AND "auth_time" IS NULL AND "auth_methods" IS NULL)
    )
);
-- Ending a session.
CREATE INDEX "token_grant_session_id" ON "connection"."token_grant" ("session_id") WHERE "session_id" IS NOT NULL;
-- Revoking a consent; the member purge.
CREATE INDEX "token_grant_member_application" ON "connection"."token_grant" ("member_id", "application_id") WHERE "member_id" IS NOT NULL;
-- Deleting an application.
CREATE INDEX "token_grant_application_id" ON "connection"."token_grant" ("application_id");
-- The service account purge.
CREATE INDEX "token_grant_service_account_id" ON "connection"."token_grant" ("service_account_id") WHERE "service_account_id" IS NOT NULL;
-- The cleanup job.
CREATE INDEX "token_grant_expires_at" ON "connection"."token_grant" ("expires_at");

-- An access token (`act_…`): presented to resource servers, which introspect it.
CREATE TABLE "connection"."access_token" (
    -- BLAKE3 of the token; the token is never stored.
    "token_hash" bytea     PRIMARY KEY,
    "grant_id"   uuid      NOT NULL REFERENCES "connection"."token_grant" ("id") ON DELETE CASCADE,
    -- Sorted; the grant's scopes, or fewer when a refresh narrowed them.
    "scopes"     text[]    NOT NULL,
    "issued_at"  timestamp NOT NULL,
    "expires_at" timestamp NOT NULL,
    CONSTRAINT "access_token_hash_length" CHECK (octet_length("token_hash") = 32)
);
-- Deleting a grant.
CREATE INDEX "access_token_grant_id" ON "connection"."access_token" ("grant_id");

-- A refresh token (`rft_…`). Each use replaces it; presenting a used one revokes its grant.
CREATE TABLE "connection"."refresh_token" (
    -- BLAKE3 of the token; the token is never stored.
    "token_hash" bytea     PRIMARY KEY,
    "grant_id"   uuid      NOT NULL REFERENCES "connection"."token_grant" ("id") ON DELETE CASCADE,
    "issued_at"  timestamp NOT NULL,
    "expires_at" timestamp NOT NULL,
    -- When it was exchanged for its successor; NULL for the grant's current token.
    "used_at"    timestamp,
    CONSTRAINT "refresh_token_hash_length" CHECK (octet_length("token_hash") = 32)
);
-- Deleting a grant.
CREATE INDEX "refresh_token_grant_id" ON "connection"."refresh_token" ("grant_id");
-- At most one current token per grant.
CREATE UNIQUE INDEX "refresh_token_current" ON "connection"."refresh_token" ("grant_id") WHERE "used_at" IS NULL;
