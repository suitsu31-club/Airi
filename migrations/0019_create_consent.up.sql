-- `connection` module: the scopes a member consented to share with an
-- application. A request for scopes the row covers skips the consent page.
-- The member's personal data: purged with them.
CREATE TABLE "connection"."consent" (
    "member_id"      uuid      NOT NULL
        REFERENCES "membership"."member" ("id") ON DELETE CASCADE,
    "application_id" uuid      NOT NULL
        REFERENCES "connection"."application" ("id") ON DELETE CASCADE,
    -- Sorted and deduplicated: everything the member consented to so far.
    "scopes"         text[]    NOT NULL,
    -- When the member last consented.
    "granted_at"     timestamp NOT NULL DEFAULT (now() AT TIME ZONE 'UTC'),
    PRIMARY KEY ("member_id", "application_id")
);

-- Deleting an application.
CREATE INDEX "consent_application_id" ON "connection"."consent" ("application_id");
