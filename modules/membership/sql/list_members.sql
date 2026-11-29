SELECT
    "id" AS "id: MemberId",
    "state" AS "state: MemberState",
    "username",
    "display_name",
    "locale",
    "created_at",
    "updated_at",
    "deleted_at"
FROM "membership"."member"
WHERE ($1::uuid IS NULL OR "id" < $1)
  AND ($2::text IS NULL OR "state" = $2)
  AND (
      $3::text IS NULL
      OR "username" LIKE ($3 || '%') ESCAPE '\'
      OR "display_name" ILIKE ('%' || $3 || '%') ESCAPE '\'
  )
ORDER BY "id" DESC
LIMIT $4
