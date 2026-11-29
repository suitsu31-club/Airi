SELECT
    "id" AS "id: ServiceAccountId",
    "state" AS "state: ServiceAccountState",
    "username",
    "display_name",
    "created_at",
    "updated_at",
    "deleted_at"
FROM "membership"."service_account"
WHERE ($1::uuid IS NULL OR "id" < $1)
  AND ($2::text IS NULL OR "state" = $2)
  AND (
      $3::text IS NULL
      OR "username" LIKE ($3 || '%') ESCAPE '\'
      OR "display_name" ILIKE ('%' || $3 || '%') ESCAPE '\'
  )
ORDER BY "id" DESC
LIMIT $4
