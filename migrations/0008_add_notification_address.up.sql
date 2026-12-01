-- `membership` module: a member may pick one verified contact address to
-- receive notices on. Without one, notices go to every verified address.
-- Removing the address clears the choice with the row; anything that
-- un-verifies an address must clear `is_notification` in the same update,
-- or `contact_address_notification_verified` rejects it.
ALTER TABLE "membership"."contact_address"
    ADD COLUMN "is_notification" boolean NOT NULL DEFAULT false;

ALTER TABLE "membership"."contact_address"
    ADD CONSTRAINT "contact_address_notification_verified"
        CHECK (NOT "is_notification" OR "verified");

-- At most one notification address per member.
CREATE UNIQUE INDEX "contact_address_one_notification"
    ON "membership"."contact_address" ("member_id")
    WHERE "is_notification";
