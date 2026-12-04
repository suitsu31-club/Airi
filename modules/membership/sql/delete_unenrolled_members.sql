WITH "stale" AS (
    SELECT m."id"
    FROM "membership"."member" AS m
    WHERE m."state" = 'invited'
      AND m."created_at" <= $1
      AND NOT EXISTS (
          SELECT 1
          FROM "membership"."invitation" AS i
          WHERE i."member_id" = m."id" AND i."expires_at" > $2
      )
    FOR UPDATE OF m SKIP LOCKED
), "edges" AS (
    DELETE FROM "membership"."invitation_tree" AS t
    USING "stale"
    WHERE t."invitee" = "stale"."id"
)
DELETE FROM "membership"."subject" AS s
USING "stale"
WHERE s."id" = "stale"."id"
RETURNING s."id" AS "id!: SubjectId"
