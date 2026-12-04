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
WHERE "accepts_join_requests"
  AND ($1::uuid IS NULL OR "id" < $1)
ORDER BY "id" DESC
LIMIT $2
