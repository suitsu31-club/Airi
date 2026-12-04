SELECT
    "id",
    "role_id" AS "role_id: RoleId",
    "role_kind" AS "role_kind: RoleKind",
    "subject_id" AS "subject_id: SubjectId",
    "subject_kind" AS "subject_kind: SubjectKind",
    "group_id" AS "group_id: GroupId",
    "valid_from",
    "valid_until",
    "created_at",
    "noticed_valid_until"
FROM "membership"."organization_role_grant"
WHERE ($1::uuid IS NULL OR "role_id" = $1)
  AND ($2::uuid IS NULL OR "subject_id" = $2)
  AND ($3::uuid IS NULL OR "group_id" = $3)
  AND ($4::uuid IS NULL OR "id" < $4)
ORDER BY "id" DESC
LIMIT $5
