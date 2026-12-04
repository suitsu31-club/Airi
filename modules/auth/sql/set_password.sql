INSERT INTO "auth"."password" ("member_id", "hash", "changed_at")
VALUES ($1, $2, $3)
ON CONFLICT ("member_id") DO UPDATE
SET "hash" = EXCLUDED."hash", "changed_at" = EXCLUDED."changed_at"
