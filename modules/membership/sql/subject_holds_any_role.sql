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
SELECT (
    EXISTS (
        SELECT 1
        FROM "membership"."organization_role_grant" AS og
        WHERE og."role_id" = ANY($3)
          AND (og."subject_id" = $1 OR og."group_id" IN (SELECT "group_id" FROM "effective"))
          AND (og."valid_from" IS NULL OR og."valid_from" <= $2)
          AND (og."valid_until" IS NULL OR og."valid_until" > $2)
    )
    OR EXISTS (
        SELECT 1
        FROM "membership"."group_role_grant" AS grg
        JOIN "membership"."group_membership" AS gm
            ON gm."group_id" = grg."group_id" AND gm."subject_id" = grg."subject_id"
        WHERE grg."role_id" = ANY($3)
          AND grg."subject_id" = $1
          AND (grg."valid_from" IS NULL OR grg."valid_from" <= $2)
          AND (grg."valid_until" IS NULL OR grg."valid_until" > $2)
          AND (gm."valid_from" IS NULL OR gm."valid_from" <= $2)
          AND (gm."valid_until" IS NULL OR gm."valid_until" > $2)
    )
) AS "holds!"
