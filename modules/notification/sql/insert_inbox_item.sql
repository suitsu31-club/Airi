INSERT INTO "notification"."inbox_item" (
    "id", "delivery_id", "subject_id", "subject_kind", "kind", "title", "body"
)
VALUES ($1, $2, $3, $4, $5, $6, $7)
ON CONFLICT ("delivery_id") DO NOTHING
