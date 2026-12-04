UPDATE "auth"."passkey"
SET "credential" = $2, "sign_count" = $3, "backup_eligible" = $4,
    "backup_state" = $5, "last_used_at" = $6
WHERE "id" = $1
  -- The counter only moves forward; an authenticator without one stays at 0.
  AND ("sign_count" < $3 OR ("sign_count" = 0 AND $3 = 0))
RETURNING "id"
