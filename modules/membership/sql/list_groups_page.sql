SELECT
    "id" AS "id: GroupId",
    "slug",
    "name",
    "description",
    "parent_id" AS "parent_id: GroupId",
    "created_at",
    "updated_at",
    "accepts_join_requests"
FROM "membership"."group"
WHERE "parent_id" IS NOT DISTINCT FROM $1
  AND ($2::uuid IS NULL OR "id" < $2)
ORDER BY "id" DESC
LIMIT $3
