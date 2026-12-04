SELECT
    gr."id" AS "id!",
    gr."role_id" AS "role_id!: RoleId",
    r."name" AS "role_name!",
    gr."group_id" AS "group_id!: GroupId",
    g."name" AS "group_name!",
    gr."subject_id" AS "subject_id!: SubjectId",
    s."kind" AS "subject_kind!: SubjectKind",
    gr."valid_until" AS "valid_until!"
FROM "membership"."group_role_grant" AS gr
JOIN "membership"."group_membership" AS gm
    ON gm."group_id" = gr."group_id" AND gm."subject_id" = gr."subject_id"
JOIN "membership"."role" AS r ON r."id" = gr."role_id"
JOIN "membership"."group" AS g ON g."id" = gr."group_id"
JOIN "membership"."subject" AS s ON s."id" = gr."subject_id"
WHERE gr."noticed_valid_until" IS DISTINCT FROM gr."valid_until"
  AND gr."valid_until" > $1
  AND gr."valid_until" <= $2
  AND (gr."valid_from" IS NULL OR gr."valid_from" <= $1)
  -- A grant whose membership closes at or before it ends with the
  -- membership, whose own notice covers it.
  AND (gm."valid_until" IS NULL OR gm."valid_until" > gr."valid_until")
