WITH RECURSIVE "effective" ("group_id", "parent_id") AS (
    SELECT g."id", g."parent_id"
    FROM "membership"."group_membership" AS gm
    JOIN "membership"."group" AS g ON g."id" = gm."group_id"
    WHERE gm."subject_id" = $1
      AND (gm."valid_from" IS NULL OR gm."valid_from" <= $2)
      AND (gm."valid_until" IS NULL OR gm."valid_until" > $2)
  UNION
    SELECT p."id", p."parent_id"
    FROM "effective" AS e
    JOIN "membership"."group" AS p ON p."id" = e."parent_id"
)
SELECT
    og."role_kind" AS "role_kind!: RoleKind",
    rp."permission_name" AS "permission_name?: PermissionName"
FROM "membership"."organization_role_grant" AS og
LEFT JOIN "membership"."role_permission" AS rp ON rp."role_id" = og."role_id"
WHERE (og."subject_id" = $1 OR og."group_id" IN (SELECT "group_id" FROM "effective"))
  AND (og."valid_from" IS NULL OR og."valid_from" <= $2)
  AND (og."valid_until" IS NULL OR og."valid_until" > $2)
