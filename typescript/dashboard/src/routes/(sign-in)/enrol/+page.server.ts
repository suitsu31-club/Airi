import { error, fail, redirect, type Cookies, type RequestEvent } from '@sveltejs/kit';
import { PasskeySignInServiceDefinition } from 'app-protobuf/auth/edge/passkey';
import { PasswordSignInServiceDefinition } from 'app-protobuf/auth/edge/password';
import { SignInServiceDefinition, SignInStepKind, type Enrolment } from 'app-protobuf/auth/edge/sign_in';
import { ClientError, RetryAfter, Status } from 'grpc-client';
import type { FormError } from '#lib/form-error.js';
import { m } from '#lib/paraglide/messages.js';
import {
	field,
	flowOf,
	methodNames,
	offered,
	refusal,
	reportFactor,
	statusOf,
	upstreamBegin
} from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

/** The page that lands a flow at COMPLETE. */
const COMPLETE_PAGE = '/sign-in/complete';

/** The enrolment flow the browser holds; without one, the visitor signs in. */
function enrolmentFlow(event: RequestEvent): string {
	const flow = flowOf(event.cookies);
	if (flow === null) redirect(303, '/sign-in');
	return flow;
}

/**
 * The failure an enrolment action shows; `invalid` for a credential
 * app-server refused. A flow that ran out goes back to this page, which
 * explains it.
 */
function enrolRefusal(e: unknown, wait: RetryAfter, cookies: Cookies, invalid: FormError) {
	switch (statusOf(e)) {
		case Status.NOT_FOUND:
			redirect(303, '/enrol');
		case Status.INVALID_ARGUMENT:
			return fail(400, invalid);
		case Status.FAILED_PRECONDITION:
			return fail(409, { error: 'not_activated' } satisfies FormError);
		default:
			return refusal(e, wait, cookies);
	}
}

export const load: PageServerLoad = async (event) => {
	const flow = enrolmentFlow(event);
	let enrolment: Enrolment;
	try {
		enrolment = await event.locals.grpc.edge(SignInServiceDefinition).getEnrolment({ flow });
	} catch (e) {
		switch (statusOf(e)) {
			case Status.NOT_FOUND:
				error(410, m.enrol_expired());
			case Status.INVALID_ARGUMENT:
				redirect(303, '/sign-in');
			default:
				throw e;
		}
	}
	if (enrolment.step?.kind === SignInStepKind.COMPLETE) redirect(303, COMPLETE_PAGE);
	return {
		username: enrolment.username ?? '',
		usernameFixed: enrolment.usernameFixed,
		displayName: enrolment.displayName ?? '',
		...(await offered(event, methodNames(enrolment.step?.methods ?? [])))
	};
};

export const actions = {
	names: async (event) => {
		const flow = enrolmentFlow(event);
		const data = await event.request.formData();
		try {
			await event.locals.grpc.edge(SignInServiceDefinition).nameEnrolment({
				flow,
				username: field(data, 'username').trim() || undefined,
				displayName: field(data, 'display_name').trim() || undefined
			});
		} catch (e) {
			switch (statusOf(e)) {
				case Status.INVALID_ARGUMENT:
					return fail(400, { error: 'invalid' } satisfies FormError);
				case Status.FAILED_PRECONDITION:
					redirect(303, COMPLETE_PAGE);
				case Status.NOT_FOUND:
					redirect(303, '/enrol');
				default:
					throw e;
			}
		}
		return { named: true };
	},
	password: async (event) => {
		const flow = enrolmentFlow(event);
		const data = await event.request.formData();
		const password = field(data, 'password');
		if (password !== field(data, 'confirm')) return fail(400, { error: 'passwords_differ' } satisfies FormError);
		return reportFactor(
			event,
			flow,
			(options) => event.locals.grpc.edge(PasswordSignInServiceDefinition).enrolPassword({ flow, password }, options),
			// INVALID_ARGUMENT carries the password rule app-server refused it by.
			(e, wait) =>
				enrolRefusal(e, wait, event.cookies, {
					error: 'invalid',
					detail: e instanceof ClientError ? e.details : undefined
				})
		);
	},
	passkeyOptions: async (event) => {
		const flow = enrolmentFlow(event);
		const wait = new RetryAfter();
		try {
			const { options } = await event.locals.grpc
				.edge(PasskeySignInServiceDefinition)
				.startPasskeyEnrolment({ flow }, wait.options);
			return { options };
		} catch (e) {
			return enrolRefusal(e, wait, event.cookies, { error: 'passkey_failed' });
		}
	},
	passkey: async (event) => {
		const flow = enrolmentFlow(event);
		const credential = field(await event.request.formData(), 'credential');
		if (credential === '') return fail(400, { error: 'passkey_failed' } satisfies FormError);
		return reportFactor(
			event,
			flow,
			(options) =>
				event.locals.grpc
					.edge(PasskeySignInServiceDefinition)
					.finishPasskeyEnrolment({ flow, name: m.enrol_passkey_name(), credential }, options),
			(e, wait) => enrolRefusal(e, wait, event.cookies, { error: 'passkey_failed' })
		);
	},
	upstream: async (event) => {
		const flow = enrolmentFlow(event);
		return upstreamBegin(event, flow, field(await event.request.formData(), 'provider'));
	}
} satisfies Actions;
