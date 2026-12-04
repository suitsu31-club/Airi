UPDATE "membership"."invitation"
SET "use_count" = "use_count" + 1
WHERE "id" = $1
  AND "kind" = 'public'
  AND "revoked_at" IS NULL
  AND "expires_at" > $2
  AND ("max_uses" IS NULL OR "use_count" < "max_uses")
RETURNING "id"
