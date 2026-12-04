UPDATE "membership"."group_membership" AS gm
SET "noticed_valid_until" = n."valid_until"
FROM unnest($1::uuid[], $2::uuid[], $3::timestamp[])
    AS n ("group_id", "subject_id", "valid_until")
WHERE gm."group_id" = n."group_id"
  AND gm."subject_id" = n."subject_id"
  AND gm."valid_until" = n."valid_until"
