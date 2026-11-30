WITH RECURSIVE "tree" ("id", "depth") AS (
    SELECT "id", 1
    FROM "membership"."group"
    WHERE "id" = $1
  UNION ALL
    SELECT c."id", t."depth" + 1
    FROM "tree" AS t
    JOIN "membership"."group" AS c ON c."parent_id" = t."id"
)
SELECT "id" AS "id!: GroupId", "depth" AS "depth!"
FROM "tree"
ORDER BY "depth"
