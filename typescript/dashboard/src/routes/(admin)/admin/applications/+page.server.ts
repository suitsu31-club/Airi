import { ApplicationServiceDefinition, ClientType } from 'app-protobuf/connection/api/application';
import { protocolOf, type ClientTypeName } from '#lib/applications.js';
import { required } from '#lib/server/admin.js';
import type { PageServerLoad } from './$types';

/** The applications members sign in to, oldest first; they stream in after the page. */
export const load: PageServerLoad = ({ locals }) => ({
	applications: required(locals.grpc.api(ApplicationServiceDefinition).listApplications({})).then(
		({ applications }) =>
			applications.map((application) => ({
				id: application.id,
				name: application.name,
				protocol: protocolOf(application),
				clientType: (application.oidc?.clientType === ClientType.PUBLIC
					? 'public'
					: 'confidential') satisfies ClientTypeName,
				redirectUris: application.oidc?.redirectUris.length ?? 0,
				hosts: application.proxy?.hosts ?? [],
				entityId: application.saml?.entityId ?? '',
				createdAt: application.createdAt ?? null
			}))
	)
});
