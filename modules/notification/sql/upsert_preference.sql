INSERT INTO "notification"."preference" (
    "subject_id", "subject_kind", "category", "channel", "enabled"
)
VALUES ($1, $2, $3, $4, $5)
ON CONFLICT ("subject_id", "category", "channel") DO UPDATE
SET "enabled" = EXCLUDED."enabled", "updated_at" = (now() AT TIME ZONE 'UTC')
