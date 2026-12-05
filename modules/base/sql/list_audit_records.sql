SELECT
    "id", "occurred_at", "action", "actor_id", "actor_kind", "credential_id",
    "subject_id", "subject_kind", "flow_id", "ip" AS "ip: std::net::IpAddr", "user_agent",
    "details"
FROM "base"."audit_record"
WHERE ($1::uuid IS NULL OR "actor_id" = $1)
  AND ($2::uuid IS NULL OR "subject_id" = $2)
  AND ($3::text IS NULL OR "action" = $3 OR starts_with("action", $3 || '.'))
  AND ($4::timestamp IS NULL OR "occurred_at" >= $4)
  AND ($5::timestamp IS NULL OR "occurred_at" < $5)
  AND "id" < $6
ORDER BY "id" DESC
LIMIT $7
