import { redirect } from '@sveltejs/kit';
import { AuthorizationServiceDefinition, NextStepKind } from 'app-protobuf/connection/edge/authorization';
import { follow, requestOf, signInPage, waiting } from '#lib/server/oauth.js';
import type { PageServerLoad } from './$types';

/**
 * Where a sign-in returns to. app-server picks the request's next step: back
 * to the application, or to another page of this site; this page only
 * follows it. A sign-in goes to the form itself: `/oauth/sign-in` would send
 * a signed-in member, whom the request asks to sign in again, back here.
 */
export const load: PageServerLoad = async ({ locals, url }) => {
	const request = requestOf(url);
	const step = await waiting(() =>
		locals.grpc.edge(AuthorizationServiceDefinition).continueAuthorization({ request })
	);
	if (step.kind === NextStepKind.SIGN_IN) redirect(303, signInPage(request));
	follow(step.location);
};
