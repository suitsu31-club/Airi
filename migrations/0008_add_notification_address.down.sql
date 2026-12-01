DROP INDEX IF EXISTS "membership"."contact_address_one_notification";
ALTER TABLE "membership"."contact_address" DROP COLUMN IF EXISTS "is_notification";
