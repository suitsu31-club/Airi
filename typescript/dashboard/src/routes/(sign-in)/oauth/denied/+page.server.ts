import { redirect } from '@sveltejs/kit';
import { AuthorizationServiceDefinition } from 'app-protobuf/connection/edge/authorization';
import { follow, requestOf, submittedRequest, waiting } from '#lib/server/oauth.js';
import { endSession } from '#lib/server/session.js';
import type { Actions, PageServerLoad } from './$types';

/** The application the signed-in member may not use. */
export const load: PageServerLoad = async ({ locals, url }) => {
	const request = requestOf(url);
	const { applicationName } = await waiting(() =>
		locals.grpc.edge(AuthorizationServiceDefinition).describeAuthorization({ request })
	);
	return { request, applicationName };
};

export const actions: Actions = {
	/** Give up: the application hears that access was denied. */
	cancel: async ({ locals, request: submission }) => {
		const request = await submittedRequest(submission);
		const step = await waiting(() =>
			locals.grpc.edge(AuthorizationServiceDefinition).cancelAuthorization({ request })
		);
		follow(step.location);
	},
	/** Sign out, and take the same request up as someone else. */
	switch: async ({ locals, cookies, request: submission }) => {
		const request = await submittedRequest(submission);
		await endSession(locals, cookies);
		redirect(303, `/oauth/sign-in?request=${encodeURIComponent(request)}`);
	}
};
