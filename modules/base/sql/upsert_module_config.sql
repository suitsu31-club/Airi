WITH "upserted" AS (
    INSERT INTO "base"."module_config" ("key", "value")
    VALUES ($1, $2)
    ON CONFLICT ("key") DO UPDATE
    SET "value" = EXCLUDED."value",
        "last_updated_at" = now() AT TIME ZONE 'UTC'
    RETURNING "key", "last_updated_at"
)
INSERT INTO "base"."audit_record" ("id", "occurred_at", "action", "actor_id", "actor_kind", "credential_id", "details")
SELECT $3, "last_updated_at", 'base.config.changed', $4, $5, $6, jsonb_build_object('key', "key")
FROM "upserted"
