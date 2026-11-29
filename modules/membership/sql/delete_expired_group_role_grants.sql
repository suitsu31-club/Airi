DELETE FROM "membership"."group_role_grant" AS g
USING "membership"."group_membership" AS gm, "membership"."subject" AS s
WHERE gm."group_id" = g."group_id"
  AND gm."subject_id" = g."subject_id"
  AND s."id" = g."subject_id"
  AND (g."valid_until" <= $1 OR gm."valid_until" <= $1)
RETURNING
    g."id" AS "id!",
    g."role_id" AS "role_id!: RoleId",
    g."group_id" AS "group_id!: GroupId",
    g."subject_id" AS "subject_id!: SubjectId",
    s."kind" AS "subject_kind!: SubjectKind"
