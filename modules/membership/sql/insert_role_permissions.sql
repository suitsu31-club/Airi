INSERT INTO "membership"."role_permission" ("role_id", "permission_name", "scope", "role_kind")
SELECT $1, n."name", $2, $3
FROM unnest($4::text[]) AS n ("name")
