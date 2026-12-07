-- `connection` module: whether an OIDC client must use PKCE.
ALTER TABLE "connection"."oidc_client"
    -- false: the client may leave PKCE out. Confidential clients only.
    ADD COLUMN "require_pkce" boolean NOT NULL DEFAULT true,
    ADD CONSTRAINT "oidc_client_public_requires_pkce"
        CHECK ("require_pkce" OR "client_type" = 'confidential');
