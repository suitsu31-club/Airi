SELECT
    i."id" AS "id: InvitationId",
    i."kind" AS "kind: InvitationKind",
    i."created_by" AS "created_by: SubjectId",
    s."kind" AS "created_by_kind?: SubjectKind",
    i."member_id" AS "member_id: MemberId",
    m."state" AS "member_state?: MemberState",
    i."group_id" AS "group_id: GroupId",
    i."max_uses",
    i."use_count",
    i."expires_at",
    i."revoked_at",
    i."created_at"
FROM "membership"."invitation" AS i
LEFT JOIN "membership"."subject" AS s ON s."id" = i."created_by"
LEFT JOIN "membership"."member" AS m ON m."id" = i."member_id"
WHERE ($1::uuid IS NULL OR i."id" < $1)
ORDER BY i."id" DESC
LIMIT $2
