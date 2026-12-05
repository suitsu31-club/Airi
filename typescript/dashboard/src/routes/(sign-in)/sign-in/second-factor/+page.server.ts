import { SignInStepKind } from 'app-protobuf/auth/edge/sign_in';
import { TotpSignInServiceDefinition } from 'app-protobuf/auth/edge/totp';
import { field, heldFlow, passkeyFinish, passkeyOptions, reportFactor, stepPage } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

/** The methods that add the second factor `@auth/policy` asks for. */
export const load: PageServerLoad = (event) => stepPage(event, SignInStepKind.SECOND_FACTOR);

export const actions = {
	totp: async (event) => {
		const flow = heldFlow(event.cookies);
		const code = field(await event.request.formData(), 'code');
		return reportFactor(event, flow, (options) =>
			event.locals.grpc.edge(TotpSignInServiceDefinition).checkTotp({ flow, code }, options)
		);
	},
	recoveryCode: async (event) => {
		const flow = heldFlow(event.cookies);
		const code = field(await event.request.formData(), 'code');
		return reportFactor(event, flow, (options) =>
			event.locals.grpc.edge(TotpSignInServiceDefinition).checkRecoveryCode({ flow, code }, options)
		);
	},
	passkeyOptions: async (event) => passkeyOptions(event, heldFlow(event.cookies)),
	passkey: async (event) => {
		const flow = heldFlow(event.cookies);
		return passkeyFinish(event, flow, field(await event.request.formData(), 'credential'));
	}
} satisfies Actions;
