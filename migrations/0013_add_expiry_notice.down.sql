DROP INDEX "membership"."group_role_grant_expiry_notice";
DROP INDEX "membership"."organization_role_grant_expiry_notice";
DROP INDEX "membership"."group_membership_expiry_notice";
ALTER TABLE "membership"."group_role_grant" DROP COLUMN "noticed_valid_until";
ALTER TABLE "membership"."organization_role_grant" DROP COLUMN "noticed_valid_until";
ALTER TABLE "membership"."group_membership" DROP COLUMN "noticed_valid_until";
