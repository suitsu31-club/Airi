import { error, fail, redirect } from '@sveltejs/kit';
import { SignInServiceDefinition } from 'app-protobuf/auth/edge/sign_in';
import { RetryAfter, Status } from 'grpc-client';
import type { FormError } from '#lib/form-error.js';
import { m } from '#lib/paraglide/messages.js';
import { setFlow, statusOf } from '#lib/server/sign-in.js';
import type { Actions } from './$types';

// No load: a link previewer opening the page must not use the link up.

export const actions = {
	/** Use the link up and begin enrolling the member it was issued for. */
	start: async ({ cookies, locals, params }) => {
		const wait = new RetryAfter();
		let flow: string;
		try {
			({ flow } = await locals.grpc
				.edge(SignInServiceDefinition)
				.startEnrolmentFromLink({ link: params.token, returnTo: '/account' }, wait.options));
		} catch (e) {
			switch (statusOf(e)) {
				case Status.NOT_FOUND:
				case Status.INVALID_ARGUMENT:
					error(404, m.enrolment_link_unavailable());
				case Status.RESOURCE_EXHAUSTED:
					return fail(429, { error: 'rate_limited', retryAfter: wait.seconds } satisfies FormError);
				default:
					throw e;
			}
		}
		setFlow(cookies, flow);
		redirect(303, '/enrol');
	}
} satisfies Actions;
