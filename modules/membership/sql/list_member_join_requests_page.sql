SELECT
    r."id",
    r."group_id" AS "group_id: GroupId",
    g."name" AS "group_name",
    r."member_id" AS "member_id: MemberId",
    m."username",
    m."display_name",
    r."state" AS "state: JoinRequestState",
    r."expires_at",
    r."decided_by" AS "decided_by: SubjectId",
    s."kind" AS "decided_by_kind?: SubjectKind",
    r."closed_at",
    r."created_at"
FROM "membership"."join_request" AS r
JOIN "membership"."group" AS g ON g."id" = r."group_id"
JOIN "membership"."member" AS m ON m."id" = r."member_id"
LEFT JOIN "membership"."subject" AS s ON s."id" = r."decided_by"
WHERE r."member_id" = $1
  AND ($2::uuid IS NULL OR r."id" < $2)
ORDER BY r."id" DESC
LIMIT $3
