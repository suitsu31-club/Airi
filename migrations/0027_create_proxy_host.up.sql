-- `connection` module: applications a reverse proxy protects (forward-auth).
ALTER TABLE "connection"."application"
    DROP CONSTRAINT "application_protocol_check",
    ADD CONSTRAINT "application_protocol_check" CHECK ("protocol" IN ('oidc', 'proxy'));

-- A host a reverse proxy protects for an application whose protocol is
-- `proxy`. A host belongs to one application at most; an application has
-- 1–20, which the service enforces.
CREATE TABLE "connection"."proxy_host" (
    -- As browsers send it in `Host`: a lowercase DNS name or IP address
    -- (IPv6 in brackets), with a port other than 80 and 443 if any.
    "host"           text PRIMARY KEY,
    "application_id" uuid NOT NULL,
    -- Always 'proxy': pins the application's protocol through the foreign key.
    "protocol"       text NOT NULL DEFAULT 'proxy' CHECK ("protocol" = 'proxy'),
    FOREIGN KEY ("application_id", "protocol")
        REFERENCES "connection"."application" ("id", "protocol") ON DELETE CASCADE,
    CONSTRAINT "proxy_host_length" CHECK (char_length("host") BETWEEN 1 AND 261),
    CONSTRAINT "proxy_host_lowercase" CHECK ("host" = lower("host"))
);

-- An application's hosts, and the parent delete.
CREATE INDEX "proxy_host_application_id" ON "connection"."proxy_host" ("application_id");
