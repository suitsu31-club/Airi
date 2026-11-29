DELETE FROM "membership"."subject" AS s
USING "membership"."service_account" AS a
WHERE a."id" = s."id"
  AND a."deleted_at" <= $1
RETURNING s."id" AS "id!: SubjectId"
