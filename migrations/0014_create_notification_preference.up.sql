-- `notification` module: a recipient's choice to receive one category of
-- notices on one channel, or not. Without a row, each kind of the category
-- goes out on its default channels. Mandatory kinds ignore it.
CREATE TABLE "notification"."preference" (
    "subject_id"   uuid      NOT NULL,
    "subject_kind" text      NOT NULL CHECK ("subject_kind" IN ('member', 'service_account')),
    -- `Category::as_str`.
    "category"     text      NOT NULL
        CHECK ("category" IN ('security', 'membership', 'administration')),
    -- `Channel::KEY`. A channel `app-server` no longer registers is ignored.
    "channel"      text      NOT NULL,
    "enabled"      boolean   NOT NULL,
    "updated_at"   timestamp NOT NULL DEFAULT (now() AT TIME ZONE 'UTC'),
    -- A subject ID names one subject whatever its kind, so the kind stays
    -- out of the key. The key's index also serves the purge's cascade.
    PRIMARY KEY ("subject_id", "category", "channel"),
    CONSTRAINT "preference_subject" FOREIGN KEY ("subject_id", "subject_kind")
        REFERENCES "membership"."subject" ("id", "kind") ON DELETE CASCADE
);
