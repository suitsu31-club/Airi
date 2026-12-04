UPDATE "membership"."group_role_grant" AS gr
SET "noticed_valid_until" = n."valid_until"
FROM unnest($1::uuid[], $2::timestamp[]) AS n ("id", "valid_until")
WHERE gr."id" = n."id" AND gr."valid_until" = n."valid_until"
