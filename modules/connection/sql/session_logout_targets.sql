SELECT sa."application_id" AS "application_id: ApplicationId",
       c."backchannel_logout_uri" AS "backchannel_logout_uri?"
FROM "connection"."session_application" AS sa
LEFT JOIN "connection"."oidc_client" AS c ON c."application_id" = sa."application_id"
WHERE sa."session_id" = $1
ORDER BY sa."application_id"
