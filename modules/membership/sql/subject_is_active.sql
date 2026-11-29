SELECT EXISTS (
    SELECT 1
    FROM "membership"."subject" AS s
    LEFT JOIN "membership"."member" AS m ON m."id" = s."id"
    LEFT JOIN "membership"."service_account" AS a ON a."id" = s."id"
    WHERE s."id" = $1
      AND s."kind" = $2
      AND coalesce(m."state", a."state") = 'active'
) AS "active!"
