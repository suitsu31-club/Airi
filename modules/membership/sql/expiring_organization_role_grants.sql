SELECT
    o."id" AS "id!",
    o."role_id" AS "role_id!: RoleId",
    r."name" AS "role_name!",
    o."subject_id" AS "subject_id?: SubjectId",
    o."subject_kind" AS "subject_kind?: SubjectKind",
    o."group_id" AS "group_id?: GroupId",
    g."name" AS "group_name?",
    o."valid_until" AS "valid_until!"
FROM "membership"."organization_role_grant" AS o
JOIN "membership"."role" AS r ON r."id" = o."role_id"
LEFT JOIN "membership"."group" AS g ON g."id" = o."group_id"
WHERE o."noticed_valid_until" IS DISTINCT FROM o."valid_until"
  AND o."valid_until" > $1
  AND o."valid_until" <= $2
  AND (o."valid_from" IS NULL OR o."valid_from" <= $1)
