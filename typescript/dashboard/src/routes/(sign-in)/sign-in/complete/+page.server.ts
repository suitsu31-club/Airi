import { completeSignIn, flowExpired, flowOf } from '#lib/server/sign-in.js';
import type { PageServerLoad } from './$types';

/** Where a flow at COMPLETE lands after a redirect: sign in, and go on. */
export const load: PageServerLoad = async (event) => {
	const flow = flowOf(event.cookies);
	if (flow === null) flowExpired(event.cookies);
	return completeSignIn(event, flow);
};
