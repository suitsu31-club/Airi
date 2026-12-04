SELECT
    t."id",
    t."inviter" AS "inviter: SubjectId",
    s."kind" AS "inviter_kind?: SubjectKind",
    t."invitee" AS "invitee: MemberId",
    t."invitation_id" AS "invitation_id: InvitationId",
    t."created_at"
FROM "membership"."invitation_tree" AS t
LEFT JOIN "membership"."subject" AS s ON s."id" = t."inviter"
WHERE ($1::uuid IS NULL OR t."inviter" = $1)
  AND ($2::uuid IS NULL OR t."invitee" = $2)
  AND ($3::uuid IS NULL OR t."id" < $3)
ORDER BY t."id" DESC
LIMIT $4
