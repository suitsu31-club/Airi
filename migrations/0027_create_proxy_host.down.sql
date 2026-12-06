DROP TABLE IF EXISTS "connection"."proxy_host";

-- Proxy applications, with their access rules, cannot outlive the protocol.
DELETE FROM "membership"."access_rule"
WHERE "resource_kind" = 'connection.application'
    AND "resource_id" IN (
        SELECT "id" FROM "connection"."application" WHERE "protocol" = 'proxy'
    );
DELETE FROM "connection"."application" WHERE "protocol" = 'proxy';

ALTER TABLE "connection"."application"
    DROP CONSTRAINT "application_protocol_check",
    ADD CONSTRAINT "application_protocol_check" CHECK ("protocol" IN ('oidc'));
