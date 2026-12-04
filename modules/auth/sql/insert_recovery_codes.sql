INSERT INTO "auth"."recovery_code" ("member_id", "code_hash", "created_at")
SELECT $1, "code_hash", $3
FROM unnest($2::bytea[]) AS "code_hash"
