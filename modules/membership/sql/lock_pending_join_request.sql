SELECT "id"
FROM "membership"."join_request"
WHERE "group_id" = $1
  AND "member_id" = $2
  AND "state" = 'pending'
  AND "expires_at" > $3
FOR UPDATE
