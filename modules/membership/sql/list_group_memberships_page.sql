SELECT
    gm."group_id" AS "group_id: GroupId",
    gm."subject_id" AS "subject_id: SubjectId",
    s."kind" AS "subject_kind: SubjectKind",
    gm."valid_from",
    gm."valid_until",
    gm."created_at",
    g."slug" AS "group_slug",
    g."name" AS "group_name",
    COALESCE(m."username", sa."username") AS "username?",
    COALESCE(m."display_name", sa."display_name") AS "display_name?"
FROM "membership"."group_membership" AS gm
JOIN "membership"."subject" AS s ON s."id" = gm."subject_id"
JOIN "membership"."group" AS g ON g."id" = gm."group_id"
LEFT JOIN "membership"."member" AS m ON m."id" = gm."subject_id"
LEFT JOIN "membership"."service_account" AS sa ON sa."id" = gm."subject_id"
WHERE gm."group_id" = $1 AND ($2::uuid IS NULL OR gm."subject_id" < $2)
ORDER BY gm."subject_id" DESC
LIMIT $3
