DELETE FROM "membership"."subject" AS s
USING "membership"."member" AS m
WHERE m."id" = s."id"
  AND m."deleted_at" <= $1
RETURNING s."id" AS "id!: SubjectId"
