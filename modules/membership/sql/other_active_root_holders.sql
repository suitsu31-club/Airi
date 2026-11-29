SELECT count(DISTINCT g."subject_id") AS "count!"
FROM "membership"."organization_role_grant" AS g
JOIN "membership"."member" AS m ON m."id" = g."subject_id"
WHERE g."role_kind" = 'root'
  AND m."state" = 'active'
  AND g."subject_id" <> $1
