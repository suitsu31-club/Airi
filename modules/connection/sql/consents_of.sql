SELECT c."application_id" AS "application_id: ApplicationId", a."name" AS "application_name", a."icon_url", c."scopes", c."granted_at"
FROM "connection"."consent" AS c JOIN "connection"."application" AS a ON a."id" = c."application_id"
WHERE c."member_id" = $1 ORDER BY c."granted_at" DESC
