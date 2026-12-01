INSERT INTO "notification"."delivery" (
    "id", "delivery_key", "kind", "subject_id", "subject_kind", "channel"
)
VALUES ($1, $2, $3, $4, $5, $6)
ON CONFLICT ("delivery_key") DO NOTHING
RETURNING
    "id" AS "id: DeliveryId",
    "delivery_key" AS "delivery_key: DeliveryKey",
    "kind",
    "subject_id" AS "subject_id: SubjectId",
    "subject_kind" AS "subject_kind: SubjectKind",
    "channel",
    "status" AS "status: DeliveryStatus",
    "message" AS "message: StoredMessage",
    "created_at",
    "finished_at"
