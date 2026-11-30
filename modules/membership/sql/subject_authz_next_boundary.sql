WITH RECURSIVE "closure" ("group_id", "parent_id") AS (
    SELECT g."id", g."parent_id"
    FROM "membership"."group_membership" AS gm
    JOIN "membership"."group" AS g ON g."id" = gm."group_id"
    WHERE gm."subject_id" = $1
  UNION
    SELECT p."id", p."parent_id"
    FROM "closure" AS c
    JOIN "membership"."group" AS p ON p."id" = c."parent_id"
),
"bounds" ("at") AS (
    SELECT unnest(ARRAY["valid_from", "valid_until"])
    FROM "membership"."group_membership"
    WHERE "subject_id" = $1
  UNION ALL
    SELECT unnest(ARRAY["valid_from", "valid_until"])
    FROM "membership"."group_role_grant"
    WHERE "subject_id" = $1
  UNION ALL
    SELECT unnest(ARRAY["valid_from", "valid_until"])
    FROM "membership"."organization_role_grant"
    WHERE "subject_id" = $1 OR "group_id" IN (SELECT "group_id" FROM "closure")
)
SELECT min("at") AS "next"
FROM "bounds"
WHERE "at" > $2
