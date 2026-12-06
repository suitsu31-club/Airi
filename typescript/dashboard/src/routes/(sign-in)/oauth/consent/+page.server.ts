import { redirect, type RequestEvent } from '@sveltejs/kit';
import { AuthorizationServiceDefinition, type NextStep } from 'app-protobuf/connection/edge/authorization';
import { Status } from 'grpc-client';
import { continuePage, follow, requestOf, submittedRequest, waiting } from '#lib/server/oauth.js';
import { memberName } from '#lib/server/session.js';
import { statusOf } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

/** What the application asks for, for the member to allow or deny. */
export const load: PageServerLoad = async ({ locals, url }) => {
	const request = requestOf(url);
	if (locals.member === null) redirect(303, continuePage(request));
	const { applicationName, iconUrl, scopes } = await waiting(() =>
		locals.grpc.edge(AuthorizationServiceDefinition).describeAuthorization({ request })
	);
	return { request, applicationName, iconUrl: iconUrl ?? null, scopes, memberName: memberName(locals) };
};

/** Give the member's answer, and go where app-server says; signed out meanwhile, sign in first. */
async function answer({ locals, request: submission }: RequestEvent, approve: boolean): Promise<never> {
	const request = await submittedRequest(submission);
	let step: NextStep;
	try {
		step = await waiting(() =>
			locals.grpc.edge(AuthorizationServiceDefinition).answerConsent({ request, approve })
		);
	} catch (e) {
		if (statusOf(e) === Status.UNAUTHENTICATED) redirect(303, continuePage(request));
		throw e;
	}
	follow(step.location);
}

export const actions: Actions = {
	approve: (event) => answer(event, true),
	deny: (event) => answer(event, false)
};
