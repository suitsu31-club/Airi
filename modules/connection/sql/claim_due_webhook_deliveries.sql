UPDATE "connection"."webhook_delivery" AS d
SET "next_attempt_at" = $2
FROM "connection"."webhook_endpoint" AS e
WHERE e."id" = d."endpoint_id"
  AND (d."endpoint_id", d."event_id") IN (
      SELECT c."endpoint_id", c."event_id"
      FROM "connection"."webhook_delivery" AS c
      JOIN "connection"."webhook_endpoint" AS ce ON ce."id" = c."endpoint_id"
      WHERE c."status" = 'pending' AND c."next_attempt_at" <= $1 AND ce."enabled"
      ORDER BY c."next_attempt_at"
      LIMIT $3
      FOR UPDATE OF c SKIP LOCKED
  )
RETURNING
    d."endpoint_id" AS "endpoint_id!: WebhookEndpointId",
    d."event_id" AS "event_id!",
    d."payload" AS "payload!",
    d."attempts" AS "attempts!",
    e."url" AS "url!",
    e."secret_encrypted" AS "secret_encrypted!: WebhookSecret"
