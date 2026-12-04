WITH "expired" AS (
    UPDATE "membership"."join_request"
    SET "state" = 'expired', "closed_at" = $1
    WHERE "state" = 'pending' AND "expires_at" <= $1
    RETURNING "id", "group_id", "member_id"
)
SELECT
    e."id" AS "id!",
    e."group_id" AS "group_id!: GroupId",
    g."name" AS "group_name!",
    e."member_id" AS "member_id!: MemberId"
FROM "expired" AS e
JOIN "membership"."group" AS g ON g."id" = e."group_id"
