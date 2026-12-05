import { EmailCodeSignInServiceDefinition } from 'app-protobuf/auth/edge/email_code';
import { PasswordSignInServiceDefinition } from 'app-protobuf/auth/edge/password';
import { SignInStepKind } from 'app-protobuf/auth/edge/sign_in';
import { RetryAfter } from 'grpc-client';
import {
	field,
	heldFlow,
	passkeyFinish,
	passkeyOptions,
	refusal,
	reportFactor,
	stepPage,
	upstreamBegin
} from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

/** The methods that begin the sign-in. */
export const load: PageServerLoad = (event) => stepPage(event, SignInStepKind.PRIMARY);

export const actions = {
	password: async (event) => {
		const flow = heldFlow(event.cookies);
		const password = field(await event.request.formData(), 'password');
		return reportFactor(event, flow, (options) =>
			event.locals.grpc.edge(PasswordSignInServiceDefinition).checkPassword({ flow, password }, options)
		);
	},
	requestCode: async (event) => {
		const flow = heldFlow(event.cookies);
		const wait = new RetryAfter();
		try {
			const { expiresAt } = await event.locals.grpc
				.edge(EmailCodeSignInServiceDefinition)
				.requestEmailCode({ flow }, wait.options);
			return { codeSent: true, expiresAt: expiresAt?.toISOString() };
		} catch (e) {
			return refusal(e, wait, event.cookies);
		}
	},
	emailCode: async (event) => {
		const flow = heldFlow(event.cookies);
		const code = field(await event.request.formData(), 'code');
		return reportFactor(event, flow, (options) =>
			event.locals.grpc.edge(EmailCodeSignInServiceDefinition).checkEmailCode({ flow, code }, options)
		);
	},
	passkeyOptions: async (event) => passkeyOptions(event, heldFlow(event.cookies)),
	passkey: async (event) => {
		const flow = heldFlow(event.cookies);
		return passkeyFinish(event, flow, field(await event.request.formData(), 'credential'));
	},
	upstream: async (event) => {
		const flow = heldFlow(event.cookies);
		return upstreamBegin(event, flow, field(await event.request.formData(), 'provider'));
	}
} satisfies Actions;
