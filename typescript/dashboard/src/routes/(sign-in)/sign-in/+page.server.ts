import { fail, type RequestEvent } from '@sveltejs/kit';
import { SignInServiceDefinition } from 'app-protobuf/auth/edge/sign_in';
import { RetryAfter } from 'grpc-client';
import type { FormError } from '#lib/form-error.js';
import {
	continueFlow,
	field,
	flowExpired,
	flowOf,
	passkeyFinish,
	passkeyOptions,
	refusal,
	setFlow,
	signInProviders,
	upstreamBegin
} from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { searchParams } = event.url;
	return {
		returnTo: searchParams.get('return_to') ?? '',
		expired: searchParams.has('expired'),
		providers: await signInProviders(event)
	};
};

/**
 * Begin a flow without an identifier, for a method that names the member
 * itself; the flow, or the failure to show.
 */
async function begin(event: RequestEvent, returnTo: string) {
	const wait = new RetryAfter();
	try {
		const { flow } = await event.locals.grpc
			.edge(SignInServiceDefinition)
			.startSignIn({ returnTo: returnTo || undefined }, wait.options);
		setFlow(event.cookies, flow);
		return flow;
	} catch (e) {
		return refusal(e, wait, event.cookies);
	}
}

export const actions = {
	identify: async (event) => {
		const data = await event.request.formData();
		const identifier = field(data, 'identifier').trim();
		if (identifier === '') return fail(400, { error: 'invalid' } satisfies FormError);
		const wait = new RetryAfter();
		let started;
		try {
			started = await event.locals.grpc
				.edge(SignInServiceDefinition)
				.startSignIn({ identifier, returnTo: field(data, 'return_to') || undefined }, wait.options);
		} catch (e) {
			return refusal(e, wait, event.cookies);
		}
		setFlow(event.cookies, started.flow);
		return continueFlow(event, started.flow, started.step);
	},
	passkeyOptions: async (event) => {
		const flow = await begin(event, event.url.searchParams.get('return_to') ?? '');
		return typeof flow === 'string' ? passkeyOptions(event, flow) : flow;
	},
	passkey: async (event) => {
		const credential = field(await event.request.formData(), 'credential');
		return passkeyFinish(event, flowOf(event.cookies) ?? flowExpired(event.cookies), credential);
	},
	upstream: async (event) => {
		const data = await event.request.formData();
		const flow = await begin(event, field(data, 'return_to'));
		return typeof flow === 'string' ? upstreamBegin(event, flow, field(data, 'provider')) : flow;
	}
} satisfies Actions;
