WITH RECURSIVE "ancestors" ("id", "parent_id") AS (
    SELECT "id", "parent_id"
    FROM "membership"."group"
    WHERE "id" = $1
  UNION
    SELECT p."id", p."parent_id"
    FROM "ancestors" AS a
    JOIN "membership"."group" AS p ON p."id" = a."parent_id"
), "organization_grants" AS (
    -- Root, or a role with the organization permission, open at $2.
    SELECT og."subject_id", og."group_id"
    FROM "membership"."organization_role_grant" AS og
    WHERE (og."valid_from" IS NULL OR og."valid_from" <= $2)
      AND (og."valid_until" IS NULL OR og."valid_until" > $2)
      AND (
          og."role_kind" = 'root'
          OR EXISTS (
              SELECT 1
              FROM "membership"."role_permission" AS rp
              WHERE rp."role_id" = og."role_id" AND rp."permission_name" = $3
          )
      )
), "granted_groups" ("id") AS (
    -- A grant on a group reaches the members of that group and of every
    -- group under it.
    SELECT "group_id"
    FROM "organization_grants"
    WHERE "group_id" IS NOT NULL
  UNION
    SELECT c."id"
    FROM "granted_groups" AS t
    JOIN "membership"."group" AS c ON c."parent_id" = t."id"
), "holders" ("subject_id") AS (
    SELECT "subject_id"
    FROM "organization_grants"
    WHERE "subject_id" IS NOT NULL
  UNION
    SELECT gm."subject_id"
    FROM "membership"."group_membership" AS gm
    WHERE gm."group_id" IN (SELECT "id" FROM "granted_groups")
      AND (gm."valid_from" IS NULL OR gm."valid_from" <= $2)
      AND (gm."valid_until" IS NULL OR gm."valid_until" > $2)
  UNION
    -- A group role with the group permission, anchored at the group or a
    -- group above it, through a direct membership there.
    SELECT grg."subject_id"
    FROM "membership"."group_role_grant" AS grg
    JOIN "membership"."group_membership" AS gm
        ON gm."group_id" = grg."group_id" AND gm."subject_id" = grg."subject_id"
    JOIN "membership"."role_permission" AS rp ON rp."role_id" = grg."role_id"
    WHERE grg."group_id" IN (SELECT "id" FROM "ancestors")
      AND rp."permission_name" = $4
      AND (grg."valid_from" IS NULL OR grg."valid_from" <= $2)
      AND (grg."valid_until" IS NULL OR grg."valid_until" > $2)
      AND (gm."valid_from" IS NULL OR gm."valid_from" <= $2)
      AND (gm."valid_until" IS NULL OR gm."valid_until" > $2)
)
SELECT m."id" AS "id!: MemberId"
FROM "holders" AS h
JOIN "membership"."member" AS m ON m."id" = h."subject_id"
WHERE m."state" = 'active'
ORDER BY m."id"
