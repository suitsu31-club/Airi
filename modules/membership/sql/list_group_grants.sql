SELECT
    g."id",
    g."role_id" AS "role_id: RoleId",
    g."group_id" AS "group_id: GroupId",
    g."subject_id" AS "subject_id: SubjectId",
    s."kind" AS "subject_kind: SubjectKind",
    g."valid_from",
    g."valid_until",
    g."created_at"
FROM "membership"."group_role_grant" AS g
JOIN "membership"."subject" AS s ON s."id" = g."subject_id"
WHERE ($1::uuid IS NULL OR g."group_id" = $1)
  AND ($2::uuid IS NULL OR g."subject_id" = $2)
  AND ($3::uuid IS NULL OR g."id" < $3)
ORDER BY g."id" DESC
LIMIT $4
