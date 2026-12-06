import { error, redirect } from '@sveltejs/kit';
import { ForwardAuthServiceDefinition, type ForwardAuthStep } from 'app-protobuf/connection/edge/forward_auth';
import { Status } from 'grpc-client';
import { m } from '#lib/paraglide/messages.js';
import { statusOf } from '#lib/server/sign-in.js';
import type { PageServerLoad } from './$types';

/**
 * Where a reverse proxy sends a browser without a grant for a protected
 * host. app-server picks the next step of the handshake: back to the host
 * with a code, to sign in first, or to the denied page; this page only
 * follows it. Signed-out visitors land here too.
 */
export const load: PageServerLoad = async ({ locals, url }) => {
	let step: ForwardAuthStep;
	try {
		step = await locals.grpc.edge(ForwardAuthServiceDefinition).beginForwardAuth({
			rd: url.searchParams.get('rd') ?? '',
			state: url.searchParams.get('state') ?? ''
		});
	} catch (e) {
		if (statusOf(e) === Status.INVALID_ARGUMENT) error(400, m.forward_auth_invalid());
		throw e;
	}
	// app-server builds every location: a protected host it checked, or a
	// page of this site.
	redirect(303, step.location, { external: true });
};
