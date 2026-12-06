DROP TABLE IF EXISTS "connection"."saml_certificate";
DROP TABLE IF EXISTS "connection"."saml_attribute";
DROP TABLE IF EXISTS "connection"."saml_service_provider";

-- SAML applications, with their access rules, cannot outlive the protocol.
DELETE FROM "membership"."access_rule"
WHERE "resource_kind" = 'connection.application'
    AND "resource_id" IN (
        SELECT "id" FROM "connection"."application" WHERE "protocol" = 'saml'
    );
DELETE FROM "connection"."application" WHERE "protocol" = 'saml';

ALTER TABLE "connection"."application"
    DROP CONSTRAINT "application_protocol_check",
    ADD CONSTRAINT "application_protocol_check" CHECK ("protocol" IN ('oidc', 'proxy'));
