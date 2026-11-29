SELECT
    gm."group_id" AS "group_id: GroupId",
    gm."subject_id" AS "subject_id: SubjectId",
    s."kind" AS "subject_kind: SubjectKind",
    gm."valid_from",
    gm."valid_until",
    gm."created_at"
FROM "membership"."group_membership" AS gm
JOIN "membership"."subject" AS s ON s."id" = gm."subject_id"
WHERE gm."group_id" = $1
  AND ($2::uuid IS NULL OR gm."subject_id" < $2)
ORDER BY gm."subject_id" DESC
LIMIT $3
