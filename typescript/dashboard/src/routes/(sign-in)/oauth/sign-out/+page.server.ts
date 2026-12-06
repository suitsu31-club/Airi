import type { RequestEvent } from '@sveltejs/kit';
import { LogoutServiceDefinition } from 'app-protobuf/connection/edge/logout';
import { follow, requestOf, submittedRequest, waiting } from '#lib/server/oauth.js';
import type { Actions, PageServerLoad } from './$types';

/** Who asks the member to sign out. */
export const load: PageServerLoad = async ({ locals, url }) => {
	const request = requestOf(url);
	const { applicationName, iconUrl } = await waiting(() =>
		locals.grpc.edge(LogoutServiceDefinition).describeLogout({ request })
	);
	return { request, applicationName: applicationName ?? null, iconUrl: iconUrl ?? null };
};

/**
 * Give the member's answer, and go where app-server says. The session
 * cookie stays: app-server ends the session only when it is the one the
 * request was made in, and `resolveSession` clears a cookie app-server no
 * longer accepts.
 */
async function answer({ locals, request: submission }: RequestEvent, confirm: boolean): Promise<never> {
	const request = await submittedRequest(submission);
	const step = await waiting(() => locals.grpc.edge(LogoutServiceDefinition).answerLogout({ request, confirm }));
	follow(step.location);
}

export const actions: Actions = {
	confirm: (event) => answer(event, true),
	decline: (event) => answer(event, false)
};
