-- `connection` module: claim settings and back-channel logout of an OIDC client.
ALTER TABLE "connection"."oidc_client"
    -- The claim names the groups and roles are released under.
    ADD COLUMN "groups_claim"           text    NOT NULL DEFAULT 'groups',
    ADD COLUMN "roles_claim"            text    NOT NULL DEFAULT 'roles',
    -- Group IDs; only these groups are released. Empty: every group. No
    -- foreign key: a deleted group just never matches.
    ADD COLUMN "group_filter"           uuid[]  NOT NULL DEFAULT '{}',
    -- Whether the `profile` claims also go in the ID token.
    ADD COLUMN "profile_in_id_token"    boolean NOT NULL DEFAULT false,
    -- Where logout tokens are posted when a session ends. NULL: none.
    ADD COLUMN "backchannel_logout_uri" text,
    ADD CONSTRAINT "oidc_client_claim_names" CHECK (
        char_length("groups_claim") BETWEEN 1 AND 255
        AND char_length("roles_claim") BETWEEN 1 AND 255
        AND "groups_claim" <> "roles_claim"
    ),
    ADD CONSTRAINT "oidc_client_group_filter_count" CHECK (cardinality("group_filter") <= 100),
    ADD CONSTRAINT "oidc_client_backchannel_logout_uri_length"
        CHECK (char_length("backchannel_logout_uri") <= 2048);

-- The applications that redeemed a code bound to an `auth` session: each is
-- sent a back-channel logout token when the session ends. No foreign key to
-- `auth.session`: a row outlives its session until the logout hook has
-- delivered (or given up on) its token, then the hook deletes it.
CREATE TABLE "connection"."session_application" (
    "session_id"     uuid      NOT NULL,
    "application_id" uuid      NOT NULL
        REFERENCES "connection"."application" ("id") ON DELETE CASCADE,
    "created_at"     timestamp NOT NULL DEFAULT (now() AT TIME ZONE 'UTC'),
    PRIMARY KEY ("session_id", "application_id")
);
-- Deleting an application.
CREATE INDEX "session_application_application_id"
    ON "connection"."session_application" ("application_id");
