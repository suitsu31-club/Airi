-- `membership` module: the expiry-notice job announces each validity window
-- once when it enters the notice period (`@membership/lifecycle`
-- `expiry_notice_days`). `noticed_valid_until` is the `valid_until` it last
-- announced; NULL before the first notice. Moving `valid_until` makes the
-- row due again, so an extended window gets a new notice.
ALTER TABLE "membership"."group_membership"
    ADD COLUMN "noticed_valid_until" timestamp;
ALTER TABLE "membership"."organization_role_grant"
    ADD COLUMN "noticed_valid_until" timestamp;
ALTER TABLE "membership"."group_role_grant"
    ADD COLUMN "noticed_valid_until" timestamp;

-- The expiry-notice job: windows not announced at their current end.
CREATE INDEX "group_membership_expiry_notice"
    ON "membership"."group_membership" ("valid_until")
    WHERE "noticed_valid_until" IS DISTINCT FROM "valid_until";
CREATE INDEX "organization_role_grant_expiry_notice"
    ON "membership"."organization_role_grant" ("valid_until")
    WHERE "noticed_valid_until" IS DISTINCT FROM "valid_until";
CREATE INDEX "group_role_grant_expiry_notice"
    ON "membership"."group_role_grant" ("valid_until")
    WHERE "noticed_valid_until" IS DISTINCT FROM "valid_until";
