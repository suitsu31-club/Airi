import { error, fail } from '@sveltejs/kit';
import {
	EmailCodeSignInServiceDefinition,
	MagicLinkResult,
	type ConfirmMagicLinkResponse,
	type OpenMagicLinkResponse
} from 'app-protobuf/auth/edge/email_code';
import { RetryAfter, Status } from 'grpc-client';
import { formErrorMessage, type FormError } from '#lib/form-error.js';
import { continueFlow, flowOf, refusal, setFlow, statusOf } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

/**
 * A mailed link. In the browser that holds its flow it counts at once;
 * in another one the visitor confirms first (`proto/auth/edge/email_code.proto`).
 */
export const load: PageServerLoad = async (event) => {
	const flow = flowOf(event.cookies);
	const wait = new RetryAfter();
	let opened: OpenMagicLinkResponse;
	try {
		opened = await event.locals.grpc
			.edge(EmailCodeSignInServiceDefinition)
			.openMagicLink({ link: event.params.token, flow: flow ?? undefined }, wait.options);
	} catch (e) {
		switch (statusOf(e)) {
			case Status.NOT_FOUND:
				return { state: 'expired' as const };
			case Status.RESOURCE_EXHAUSTED:
				error(429, formErrorMessage({ error: 'rate_limited', retryAfter: wait.seconds }));
			default:
				throw e;
		}
	}
	switch (opened.result) {
		case MagicLinkResult.ACCEPTED:
			// Only the browser holding the link's flow gets here.
			return continueFlow(event, flow ?? '', opened.step);
		case MagicLinkResult.CONFIRMATION_REQUIRED:
			return { state: 'confirm' as const, username: opened.username ?? '' };
		case MagicLinkResult.WRONG_BROWSER:
			return { state: 'wrong_browser' as const };
		default:
			return { state: 'rejected' as const };
	}
};

export const actions = {
	confirm: async (event) => {
		const wait = new RetryAfter();
		let confirmed: ConfirmMagicLinkResponse;
		try {
			confirmed = await event.locals.grpc
				.edge(EmailCodeSignInServiceDefinition)
				.confirmMagicLink({ link: event.params.token }, wait.options);
		} catch (e) {
			if (statusOf(e) === Status.NOT_FOUND) return fail(404, { error: 'expired' } satisfies FormError);
			return refusal(e, wait, event.cookies);
		}
		setFlow(event.cookies, confirmed.flow);
		if (!confirmed.accepted) return fail(400, { error: 'rejected' } satisfies FormError);
		return continueFlow(event, confirmed.flow, confirmed.step);
	}
} satisfies Actions;
