ALTER TABLE "connection"."saml_service_provider"
    DROP CONSTRAINT "saml_service_provider_slo_url_length",
    DROP COLUMN "slo_binding",
    DROP COLUMN "slo_url";
