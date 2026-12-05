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
    og."id",
    og."role_id" AS "role_id: RoleId",
    r."name" AS "role_name",
    og."subject_id" AS "subject_id: SubjectId",
    og."subject_kind" AS "subject_kind: SubjectKind",
    og."group_id" AS "group_id: GroupId",
    hg."name" AS "group_name?",
    og."valid_from",
    og."valid_until",
    og."created_at"
FROM "membership"."organization_role_grant" AS og
JOIN "membership"."role" AS r ON r."id" = og."role_id"
LEFT JOIN "membership"."group" AS hg ON hg."id" = og."group_id"
WHERE og."subject_id" = $1 OR og."group_id" IN (SELECT "group_id" FROM "effective")
ORDER BY og."id" DESC
