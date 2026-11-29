WITH RECURSIVE "chain" ("id", "parent_id", "depth") AS (
    SELECT "id", "parent_id", 0
    FROM "membership"."group"
    WHERE "id" = $1
  UNION ALL
    SELECT p."id", p."parent_id", c."depth" + 1
    FROM "chain" AS c
    JOIN "membership"."group" AS p ON p."id" = c."parent_id"
)
SELECT "id" AS "id!: GroupId"
FROM "chain"
ORDER BY "depth"
