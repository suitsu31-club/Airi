ALTER TABLE "connection"."oidc_client"
    DROP CONSTRAINT "oidc_client_public_requires_pkce",
    DROP COLUMN "require_pkce";
