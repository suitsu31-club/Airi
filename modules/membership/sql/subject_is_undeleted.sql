SELECT EXISTS (
    SELECT 1
    FROM "membership"."subject" AS s
    LEFT JOIN "membership"."member" AS m ON m."id" = s."id"
    LEFT JOIN "membership"."service_account" AS sa ON sa."id" = s."id"
    WHERE s."id" = $1
      AND s."kind" = $2
      AND COALESCE(m."state", sa."state") <> 'deleted'
) AS "undeleted!"
