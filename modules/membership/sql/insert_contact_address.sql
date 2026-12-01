INSERT INTO "membership"."contact_address"
    ("id", "member_id", "address", "verified", "is_primary")
VALUES ($1, $2, $3, $4, NOT EXISTS (
    SELECT 1 FROM "membership"."contact_address" WHERE "member_id" = $2
))
RETURNING
    "id" AS "id: ContactAddressId",
    "member_id" AS "member_id: MemberId",
    "address" AS "address: EmailAddress",
    "verified",
    "is_primary",
    "created_at",
    "is_notification"
