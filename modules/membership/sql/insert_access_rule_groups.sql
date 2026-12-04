INSERT INTO "membership"."access_rule_group" ("resource_kind", "resource_id", "group_id")
SELECT $1, $2, g."id"
FROM unnest($3::uuid[]) AS g ("id")
