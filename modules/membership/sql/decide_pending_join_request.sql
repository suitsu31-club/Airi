UPDATE "membership"."join_request"
SET "state" = $3, "decided_by" = $4, "closed_at" = $5
WHERE "group_id" = $1
  AND "member_id" = $2
  AND "state" = 'pending'
  AND "expires_at" > $5
RETURNING "id"
