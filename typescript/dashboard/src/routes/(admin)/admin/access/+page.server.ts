import { ApplicationServiceDefinition } from 'app-protobuf/connection/api/application';
import { required } from '#lib/server/admin.js';
import type { PageServerLoad } from './$types';

/** The applications, each with an access rule to open; streamed after the page. */
export const load: PageServerLoad = ({ locals }) => ({
	applications: required(locals.grpc.api(ApplicationServiceDefinition).listApplications({})).then(({ applications }) =>
		applications.map(({ id, name, launchUrl }) => ({ id, name, launchUrl: launchUrl ?? null }))
	)
});
