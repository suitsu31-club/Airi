-- `connection` module: applications that speak SAML 2.0, and the
-- certificates this identity provider signs SAML messages with.
ALTER TABLE "connection"."application"
    DROP CONSTRAINT "application_protocol_check",
    ADD CONSTRAINT "application_protocol_check" CHECK ("protocol" IN ('oidc', 'proxy', 'saml'));

-- The service provider of an application whose protocol is `saml`.
CREATE TABLE "connection"."saml_service_provider" (
    "application_id" uuid PRIMARY KEY,
    -- Always 'saml': pins the application's protocol through the foreign key.
    "protocol"       text NOT NULL DEFAULT 'saml' CHECK ("protocol" = 'saml'),
    -- The SP's entityID: an absolute URI, one application's only.
    "entity_id"      text NOT NULL UNIQUE,
    -- Where responses are posted (HTTP-POST binding); the first is the default.
    "acs_urls"       text[] NOT NULL,
    "name_id_format" text NOT NULL
        CHECK ("name_id_format" IN ('persistent', 'email_address', 'transient')),
    -- DER of the SP's signing certificate. NULL: none given.
    "sp_certificate" bytea,
    FOREIGN KEY ("application_id", "protocol")
        REFERENCES "connection"."application" ("id", "protocol") ON DELETE CASCADE,
    CONSTRAINT "saml_service_provider_entity_id_length" CHECK (char_length("entity_id") BETWEEN 1 AND 1024),
    CONSTRAINT "saml_service_provider_acs_urls_count" CHECK (cardinality("acs_urls") BETWEEN 1 AND 20),
    CONSTRAINT "saml_service_provider_sp_certificate_length"
        CHECK (octet_length("sp_certificate") BETWEEN 1 AND 16384)
);

-- The attributes released to a service provider: which claim goes out
-- under which SAML attribute name.
CREATE TABLE "connection"."saml_attribute" (
    "application_id" uuid NOT NULL
        REFERENCES "connection"."saml_service_provider" ("application_id") ON DELETE CASCADE,
    "name"           text NOT NULL,
    "name_format"    text NOT NULL CHECK ("name_format" IN ('unspecified', 'uri', 'basic')),
    -- The OIDC claim whose value the attribute carries.
    "source"         text NOT NULL CHECK ("source" IN (
        'sub', 'name', 'preferred_username', 'email', 'email_verified', 'locale', 'groups', 'roles')),
    PRIMARY KEY ("application_id", "name"),
    CONSTRAINT "saml_attribute_name_length" CHECK (char_length("name") BETWEEN 1 AND 255)
);

-- The certificates (RSA-2048, self-signed) SAML messages are signed with.
-- One is active and signs; a pending one is published in the IdP metadata
-- before an administrator activates it; a retired one is kept, without its
-- private key, for the record. A cancelled pending one is deleted.
CREATE TABLE "connection"."saml_certificate" (
    "id"           uuid      PRIMARY KEY,
    "state"        text      NOT NULL CHECK ("state" IN ('pending', 'active', 'retired')),
    -- PKCS#8 DER of the RSA-2048 private key, as plaintext like
    -- `signing_key` (#33). NULL once retired.
    "private_key"  bytea,
    -- DER of the self-signed X.509 certificate.
    "certificate"  bytea     NOT NULL,
    -- The certificate's notAfter.
    "not_after"    timestamp NOT NULL,
    "created_at"   timestamp NOT NULL DEFAULT (now() AT TIME ZONE 'UTC'),
    -- NULL while pending.
    "activated_at" timestamp,
    -- NULL until retired.
    "retired_at"   timestamp,
    CONSTRAINT "saml_certificate_private_key_kept"
        CHECK (("state" = 'retired') = ("private_key" IS NULL)),
    CONSTRAINT "saml_certificate_activated"
        CHECK (("state" = 'pending') = ("activated_at" IS NULL)),
    CONSTRAINT "saml_certificate_retired_at"
        CHECK (("state" = 'retired') = ("retired_at" IS NOT NULL))
);

-- At most one certificate signs, and at most one waits to.
CREATE UNIQUE INDEX "saml_certificate_one_active" ON "connection"."saml_certificate" ("state")
    WHERE "state" = 'active';
CREATE UNIQUE INDEX "saml_certificate_one_pending" ON "connection"."saml_certificate" ("state")
    WHERE "state" = 'pending';
