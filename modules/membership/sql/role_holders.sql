WITH RECURSIVE "tree" ("id") AS (
    SELECT "group_id"
    FROM "membership"."organization_role_grant"
    WHERE "role_id" = $1 AND "group_id" IS NOT NULL
  UNION
    SELECT c."id"
    FROM "tree" AS t
    JOIN "membership"."group" AS c ON c."parent_id" = t."id"
)
SELECT "subject_id" AS "subject_id!: SubjectId"
FROM "membership"."organization_role_grant"
WHERE "role_id" = $1 AND "subject_id" IS NOT NULL
UNION
SELECT gm."subject_id"
FROM "membership"."group_membership" AS gm
WHERE gm."group_id" IN (SELECT "id" FROM "tree")
UNION
SELECT "subject_id"
FROM "membership"."group_role_grant"
WHERE "role_id" = $1
