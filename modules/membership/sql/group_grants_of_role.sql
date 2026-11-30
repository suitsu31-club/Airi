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
WHERE g."role_id" = $1
