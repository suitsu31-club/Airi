SELECT
    grg."group_id" AS "group_id!: GroupId",
    rp."permission_name" AS "permission_name!: PermissionName"
FROM "membership"."group_role_grant" AS grg
JOIN "membership"."group_membership" AS gm
    ON gm."group_id" = grg."group_id" AND gm."subject_id" = grg."subject_id"
JOIN "membership"."role_permission" AS rp ON rp."role_id" = grg."role_id"
WHERE grg."subject_id" = $1
  AND (grg."valid_from" IS NULL OR grg."valid_from" <= $2)
  AND (grg."valid_until" IS NULL OR grg."valid_until" > $2)
  AND (gm."valid_from" IS NULL OR gm."valid_from" <= $2)
  AND (gm."valid_until" IS NULL OR gm."valid_until" > $2)
