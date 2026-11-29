INSERT INTO "membership"."permission" ("name", "scope", "access", "description")
SELECT p."name", p."scope", p."access", p."description"
FROM unnest($1::text[], $2::text[], $3::text[], $4::text[])
    AS p ("name", "scope", "access", "description")
ON CONFLICT ("name") DO UPDATE
SET "scope" = excluded."scope",
    "access" = excluded."access",
    "description" = excluded."description"
