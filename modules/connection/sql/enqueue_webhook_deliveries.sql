INSERT INTO "connection"."webhook_delivery"
    ("endpoint_id", "event_id", "event_type", "payload", "next_attempt_at", "created_at")
SELECT e."id", $1, $2, $3, $4, $4
FROM "connection"."webhook_endpoint" AS e
WHERE e."enabled" AND $2 = ANY (e."event_types")
