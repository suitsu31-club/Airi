DELETE FROM "membership"."role_permission" AS rp
USING unnest($1::text[], $2::text[]) AS d ("name", "scope")
WHERE rp."permission_name" = d."name"
  AND rp."scope" <> d."scope"
