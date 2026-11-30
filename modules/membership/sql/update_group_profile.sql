UPDATE "membership"."group"
SET "slug" = COALESCE($2, "slug"),
    "name" = COALESCE($3, "name"),
    "description" = COALESCE($4, "description"),
    "updated_at" = $5
WHERE "id" = $1
RETURNING
    "id" AS "id: GroupId",
    "slug",
    "name",
    "description",
    "parent_id" AS "parent_id: GroupId",
    "created_at",
    "updated_at"
