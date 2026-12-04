SELECT
    gm."group_id" AS "group_id!: GroupId",
    g."name" AS "group_name!",
    gm."subject_id" AS "subject_id!: SubjectId",
    s."kind" AS "subject_kind!: SubjectKind",
    gm."valid_until" AS "valid_until!"
FROM "membership"."group_membership" AS gm
JOIN "membership"."group" AS g ON g."id" = gm."group_id"
JOIN "membership"."subject" AS s ON s."id" = gm."subject_id"
WHERE gm."noticed_valid_until" IS DISTINCT FROM gm."valid_until"
  AND gm."valid_until" > $1
  AND gm."valid_until" <= $2
  AND (gm."valid_from" IS NULL OR gm."valid_from" <= $1)
