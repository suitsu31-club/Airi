ALTER TABLE "connection"."saml_service_provider"
    -- The SP's SingleLogoutService URL for logout responses. NULL: it has
    -- none, and can't sign members out here.
    ADD COLUMN "slo_url" text,
    -- The binding that URL takes.
    ADD COLUMN "slo_binding" text NOT NULL DEFAULT 'redirect'
        CHECK ("slo_binding" IN ('redirect', 'post')),
    ADD CONSTRAINT "saml_service_provider_slo_url_length"
        CHECK (char_length("slo_url") BETWEEN 1 AND 2048);
