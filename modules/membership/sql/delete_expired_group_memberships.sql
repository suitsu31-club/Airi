DELETE FROM "membership"."group_membership" AS gm
USING "membership"."subject" AS s
WHERE s."id" = gm."subject_id"
  AND gm."valid_until" <= $1
RETURNING
    gm."group_id" AS "group_id!: GroupId",
    gm."subject_id" AS "subject_id!: SubjectId",
    s."kind" AS "subject_kind!: SubjectKind"
