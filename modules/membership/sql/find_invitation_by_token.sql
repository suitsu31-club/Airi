SELECT
    i."id" AS "id: InvitationId",
    i."kind" AS "kind: InvitationKind",
    i."created_by" AS "created_by: SubjectId",
    s."kind" AS "created_by_kind?: SubjectKind",
    COALESCE(cm."display_name", ca."display_name") AS "inviter_name",
    i."member_id" AS "member_id: MemberId",
    m."state" AS "member_state?: MemberState",
    m."username" AS "member_username?",
    m."display_name" AS "member_display_name?",
    i."group_id" AS "group_id: GroupId",
    g."name" AS "group_name?",
    i."max_uses",
    i."use_count",
    i."expires_at",
    i."revoked_at"
FROM "membership"."invitation" AS i
LEFT JOIN "membership"."subject" AS s ON s."id" = i."created_by"
LEFT JOIN "membership"."member" AS cm ON cm."id" = i."created_by"
LEFT JOIN "membership"."service_account" AS ca ON ca."id" = i."created_by"
LEFT JOIN "membership"."member" AS m ON m."id" = i."member_id"
LEFT JOIN "membership"."group" AS g ON g."id" = i."group_id"
WHERE i."token_hash" = $1
