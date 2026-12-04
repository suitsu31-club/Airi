-- A member's password, as an Argon2id hash. At most one per member: setting
-- a new one replaces it. Deleted with the member when the member is purged.
CREATE TABLE "auth"."password" (
    "member_id"  uuid      PRIMARY KEY
        REFERENCES "membership"."member" ("id") ON DELETE CASCADE,
    -- A PHC string (`$argon2id$v=19$m=…,t=…,p=…$salt$hash`). Rewritten with
    -- the configured parameters at the first sign-in after they change.
    "hash"       text      NOT NULL,
    -- When the member last set it; rewriting the hash doesn't count.
    "changed_at" timestamp NOT NULL DEFAULT (now() AT TIME ZONE 'UTC'),
    CONSTRAINT "password_hash_phc" CHECK ("hash" LIKE '$%')
);

-- A member's TOTP authenticator (RFC 6238: HMAC-SHA1, 6 digits, 30-second
-- steps). At most one per member: enrolling again replaces it. Deleted by
-- its member, and with the member when the member is purged.
CREATE TABLE "auth"."totp" (
    "member_id"      uuid      PRIMARY KEY
        REFERENCES "membership"."member" ("id") ON DELETE CASCADE,
    -- The shared secret, in plaintext (decided in #26).
    "secret"         bytea     NOT NULL,
    -- The last time step (Unix seconds / 30) a code was accepted for, the
    -- enrolment's confirmation included. A code of this step or an earlier
    -- one is refused, so a code works once.
    "last_used_step" bigint    NOT NULL,
    "created_at"     timestamp NOT NULL DEFAULT (now() AT TIME ZONE 'UTC'),
    -- NULL: never used to sign in.
    "last_used_at"   timestamp,
    CONSTRAINT "totp_secret_length" CHECK (octet_length("secret") BETWEEN 16 AND 64),
    CONSTRAINT "totp_last_used_step_range" CHECK ("last_used_step" >= 0)
);

-- A member's unused recovery codes: each works once as a second factor, in
-- place of a TOTP code. Deleted when used, when the member regenerates them,
-- and with the member when the member is purged.
CREATE TABLE "auth"."recovery_code" (
    "member_id"  uuid      NOT NULL
        REFERENCES "membership"."member" ("id") ON DELETE CASCADE,
    -- The BLAKE3 hash of the member ID and the normalized code; the code
    -- itself is shown only when generated.
    "code_hash"  bytea     NOT NULL,
    "created_at" timestamp NOT NULL DEFAULT (now() AT TIME ZONE 'UTC'),
    -- Also the index of listing, counting and the member purge.
    PRIMARY KEY ("member_id", "code_hash"),
    CONSTRAINT "recovery_code_hash_length" CHECK (octet_length("code_hash") = 32)
);
