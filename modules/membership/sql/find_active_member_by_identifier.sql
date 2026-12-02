SELECT m."id" AS "id!: MemberId"
FROM "membership"."member" AS m
WHERE m."state" = 'active' AND m."username" = lower($1)
UNION ALL
SELECT m."id"
FROM "membership"."contact_address" AS ca
JOIN "membership"."member" AS m ON m."id" = ca."member_id"
WHERE m."state" = 'active' AND ca."verified" AND lower(ca."address") = lower($1)
LIMIT 1
