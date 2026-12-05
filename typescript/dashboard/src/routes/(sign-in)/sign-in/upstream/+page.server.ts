import { SignInServiceDefinition, type SignInStep } from 'app-protobuf/auth/edge/sign_in';
import { Status } from 'grpc-client';
import { continueFlow, flowExpired, flowOf, statusOf } from '#lib/server/sign-in.js';
import type { PageServerLoad } from './$types';

/**
 * Where an upstream provider's callback sends the browser back
 * (`UPSTREAM_LANDING`), with `?upstream=<outcome>`.
 */
export const load: PageServerLoad = async (event) => {
	const outcome = event.url.searchParams.get('upstream') ?? 'failed';
	const flow = flowOf(event.cookies);
	const signIn = event.locals.grpc.edge(SignInServiceDefinition);
	if (outcome === 'accepted') {
		if (flow === null) flowExpired(event.cookies);
		let step: SignInStep | undefined;
		try {
			({ step } = await signIn.getSignInStep({ flow }));
		} catch (e) {
			if (statusOf(e) === Status.NOT_FOUND) flowExpired(event.cookies);
			throw e;
		}
		return continueFlow(event, flow, step);
	}
	// An enrolment can try another credential in the same flow.
	const enrolling =
		flow !== null &&
		(await signIn.getEnrolment({ flow }).then(
			() => true,
			() => false
		));
	return { outcome, enrolling };
};
