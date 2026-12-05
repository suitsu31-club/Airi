SELECT
    g."id",
    g."role_id" AS "role_id: RoleId",
    g."group_id" AS "group_id: GroupId",
    g."subject_id" AS "subject_id: SubjectId",
    s."kind" AS "subject_kind: SubjectKind",
    g."valid_from",
    g."valid_until",
    g."created_at",
    r."name" AS "role_name",
    gp."name" AS "group_name",
    COALESCE(m."username", sa."username") AS "username?",
    COALESCE(m."display_name", sa."display_name") AS "display_name?"
FROM "membership"."group_role_grant" AS g
JOIN "membership"."subject" AS s ON s."id" = g."subject_id"
JOIN "membership"."role" AS r ON r."id" = g."role_id"
JOIN "membership"."group" AS gp ON gp."id" = g."group_id"
LEFT JOIN "membership"."member" AS m ON m."id" = g."subject_id"
LEFT JOIN "membership"."service_account" AS sa ON sa."id" = g."subject_id"
WHERE ($1::uuid IS NULL OR g."group_id" = $1)
  AND ($2::uuid IS NULL OR g."subject_id" = $2)
  AND ($3::uuid IS NULL OR g."id" < $3)
ORDER BY g."id" DESC
LIMIT $4
