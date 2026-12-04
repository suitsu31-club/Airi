INSERT INTO "auth"."totp" ("member_id", "secret", "last_used_step", "created_at")
VALUES ($1, $2, $3, $4)
-- Enrolling again starts over: a new secret, never used to sign in.
ON CONFLICT ("member_id") DO UPDATE
SET "secret" = EXCLUDED."secret", "last_used_step" = EXCLUDED."last_used_step",
    "created_at" = EXCLUDED."created_at", "last_used_at" = NULL
RETURNING
    "member_id" AS "member_id: MemberId", "secret", "last_used_step",
    "created_at", "last_used_at"
