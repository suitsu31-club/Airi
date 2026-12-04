INSERT INTO "membership"."access_rule_role" ("resource_kind", "resource_id", "role_id")
SELECT $1, $2, r."id"
FROM unnest($3::uuid[]) AS r ("id")
