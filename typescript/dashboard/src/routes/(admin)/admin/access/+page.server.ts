import { ApplicationServiceDefinition } from 'app-protobuf/connection/api/application';
import { required } from '#lib/server/admin.js';
import type { PageServerLoad } from './$types';

/** The applications, each with an access rule to open. */
export const load: PageServerLoad = async ({ locals }) => {
	const { applications } = await required(locals.grpc.api(ApplicationServiceDefinition).listApplications({}));
	return {
		applications: applications.map(({ id, name, launchUrl }) => ({ id, name, launchUrl: launchUrl ?? null }))
	};
};
