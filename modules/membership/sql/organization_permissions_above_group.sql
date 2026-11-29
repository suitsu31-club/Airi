WITH RECURSIVE "chain" ("id", "parent_id") AS (
    SELECT "id", "parent_id"
    FROM "membership"."group"
    WHERE "id" = $1
  UNION ALL
    SELECT p."id", p."parent_id"
    FROM "chain" AS c
    JOIN "membership"."group" AS p ON p."id" = c."parent_id"
)
SELECT DISTINCT rp."permission_name" AS "permission_name!"
FROM "membership"."organization_role_grant" AS og
JOIN "chain" AS c ON c."id" = og."group_id"
JOIN "membership"."role_permission" AS rp ON rp."role_id" = og."role_id"
WHERE og."valid_until" IS NULL OR og."valid_until" > $2
