INSERT INTO "base"."audit_record" (
    "id", "occurred_at", "action", "actor_id", "actor_kind", "credential_id",
    "subject_id", "subject_kind", "flow_id", "ip", "user_agent", "details"
)
SELECT * FROM unnest(
    $1::uuid[], $2::timestamp[], $3::text[], $4::uuid[], $5::text[], $6::uuid[],
    $7::uuid[], $8::text[], $9::uuid[], $10::inet[], $11::text[], $12::jsonb[]
)
ON CONFLICT ("id") DO NOTHING
