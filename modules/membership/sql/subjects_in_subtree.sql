WITH RECURSIVE "tree" ("id") AS (
    SELECT "id"
    FROM "membership"."group"
    WHERE "id" = $1
  UNION ALL
    SELECT c."id"
    FROM "tree" AS t
    JOIN "membership"."group" AS c ON c."parent_id" = t."id"
)
SELECT DISTINCT gm."subject_id" AS "subject_id!: SubjectId"
FROM "membership"."group_membership" AS gm
WHERE gm."group_id" IN (SELECT "id" FROM "tree")
