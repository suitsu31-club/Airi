UPDATE "membership"."member"
SET "display_name" = COALESCE($2, "display_name"),
    "locale" = CASE WHEN $3 THEN $4 ELSE "locale" END,
    "updated_at" = $5
WHERE "id" = $1 AND "state" <> 'deleted'
RETURNING
    "id" AS "id: MemberId",
    "state" AS "state: MemberState",
    "username",
    "display_name",
    "locale",
    "created_at",
    "updated_at",
    "deleted_at"
