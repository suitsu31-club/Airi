-- `membership` module: access rules, who may use a resource another module
-- owns (an application of `connection`, for example). The owning module
-- creates the rule when it creates the resource and deletes it with the
-- resource; `membership` never interprets the resource's kind or ID.
--
-- A new rule admits nobody but the resource's owner. Groups, roles or
-- every active member are added to it explicitly. A member that is not
-- active is never admitted, whatever the rule says.
CREATE TABLE "membership"."access_rule" (
    -- What the resource is, named by the module that owns it, e.g.
    -- `connection.application`.
    "resource_kind" text      NOT NULL,
    -- The resource's ID in the module that owns it.
    "resource_id"   uuid      NOT NULL,
    -- The subject the resource belongs to: admitted while it is an active
    -- member, and allowed to manage the rule. NULL for a resource created
    -- without an owner, and once the owner is purged.
    "owner_id"      uuid,
    "owner_kind"    text,
    -- Whether every active member is admitted.
    "everyone"      boolean   NOT NULL DEFAULT false,
    "created_at"    timestamp NOT NULL DEFAULT (now() AT TIME ZONE 'UTC'),
    "updated_at"    timestamp NOT NULL DEFAULT (now() AT TIME ZONE 'UTC'),
    PRIMARY KEY ("resource_kind", "resource_id"),
    CONSTRAINT "access_rule_owner" FOREIGN KEY ("owner_id", "owner_kind")
        REFERENCES "membership"."subject" ("id", "kind") ON DELETE SET NULL,
    CONSTRAINT "access_rule_owner_kind_paired"
        CHECK (("owner_id" IS NULL) = ("owner_kind" IS NULL)),
    -- Same rule as `permission.name`.
    CONSTRAINT "access_rule_resource_kind_format" CHECK (
        length("resource_kind") <= 128
        AND "resource_kind" ~ '^[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*)*$'
    )
);

-- The purge's `SET NULL`.
CREATE INDEX "access_rule_owner_id" ON "membership"."access_rule" ("owner_id")
    WHERE "owner_id" IS NOT NULL;

-- Groups a rule admits: their members, and the members of every group
-- under them, while the membership's window is open. Deleting the group or
-- the rule removes the row.
CREATE TABLE "membership"."access_rule_group" (
    "resource_kind" text NOT NULL,
    "resource_id"   uuid NOT NULL,
    "group_id"      uuid NOT NULL
        REFERENCES "membership"."group" ("id") ON DELETE CASCADE,
    PRIMARY KEY ("resource_kind", "resource_id", "group_id"),
    CONSTRAINT "access_rule_group_rule" FOREIGN KEY ("resource_kind", "resource_id")
        REFERENCES "membership"."access_rule" ("resource_kind", "resource_id")
        ON DELETE CASCADE
);

-- Deleting a group.
CREATE INDEX "access_rule_group_group_id" ON "membership"."access_rule_group" ("group_id");

-- Roles a rule admits: their holders, while the grant's window (and, for a
-- grant through a group, the membership's) is open. Deleting the role or
-- the rule removes the row.
CREATE TABLE "membership"."access_rule_role" (
    "resource_kind" text NOT NULL,
    "resource_id"   uuid NOT NULL,
    "role_id"       uuid NOT NULL
        REFERENCES "membership"."role" ("id") ON DELETE CASCADE,
    PRIMARY KEY ("resource_kind", "resource_id", "role_id"),
    CONSTRAINT "access_rule_role_rule" FOREIGN KEY ("resource_kind", "resource_id")
        REFERENCES "membership"."access_rule" ("resource_kind", "resource_id")
        ON DELETE CASCADE
);

-- Deleting a role.
CREATE INDEX "access_rule_role_role_id" ON "membership"."access_rule_role" ("role_id");
