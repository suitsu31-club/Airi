UPDATE "membership"."organization_role_grant" AS o
SET "noticed_valid_until" = n."valid_until"
FROM unnest($1::uuid[], $2::timestamp[]) AS n ("id", "valid_until")
WHERE o."id" = n."id" AND o."valid_until" = n."valid_until"
