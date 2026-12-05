import { ApplicationServiceDefinition, ClientType } from 'app-protobuf/connection/api/application';
import type { ClientTypeName } from '#lib/applications.js';
import { required } from '#lib/server/admin.js';
import type { PageServerLoad } from './$types';

/** The applications members sign in to, oldest first; they stream in after the page. */
export const load: PageServerLoad = ({ locals }) => ({
	applications: required(locals.grpc.api(ApplicationServiceDefinition).listApplications({})).then(
		({ applications }) =>
			applications.map(({ id, name, oidc, createdAt }) => ({
				id,
				name,
				clientType: (oidc?.clientType === ClientType.PUBLIC ? 'public' : 'confidential') satisfies ClientTypeName,
				redirectUris: oidc?.redirectUris.length ?? 0,
				createdAt: createdAt ?? null
			}))
	)
});
