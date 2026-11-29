WITH RECURSIVE "effective" ("group_id", "parent_id", "direct") AS (
    SELECT g."id", g."parent_id", true
    FROM "membership"."group_membership" AS gm
    JOIN "membership"."group" AS g ON g."id" = gm."group_id"
    WHERE gm."subject_id" = $1
      AND (gm."valid_from" IS NULL OR gm."valid_from" <= $2)
      AND (gm."valid_until" IS NULL OR gm."valid_until" > $2)
  UNION
    SELECT p."id", p."parent_id", false
    FROM "effective" AS e
    JOIN "membership"."group" AS p ON p."id" = e."parent_id"
)
SELECT "group_id" AS "group_id!: GroupId", bool_or("direct") AS "direct!"
FROM "effective"
GROUP BY "group_id"
