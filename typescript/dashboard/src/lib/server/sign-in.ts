/**
 * The sign-in flow's pages, on the web server's side. The flow and its
 * rules live in app-server (`proto/auth/edge/sign_in.proto`): a page renders
 * the step it is given, and each action calls one RPC and goes where the
 * answer says.
 */
import { error, fail, redirect, type ActionFailure, type Cookies, type RequestEvent } from '@sveltejs/kit';
import { AuthMethod } from 'app-protobuf/auth/api/session';
import { PasskeySignInServiceDefinition } from 'app-protobuf/auth/edge/passkey';
import {
	SignInServiceDefinition,
	SignInStepKind,
	type CompleteSignInResponse,
	type SignInStep
} from 'app-protobuf/auth/edge/sign_in';
import { UpstreamSignInServiceDefinition, type UpstreamAuthorization } from 'app-protobuf/auth/edge/upstream';
import { ClientError, RetryAfter, Status } from 'grpc-client';
import type { FormError } from '#lib/form-error.js';
import { m } from '#lib/paraglide/messages.js';
import { setSessionCookie, SIGN_IN_PAGE } from '#lib/server/session.js';

/**
 * The cookie that holds the flow's ID (`StartSignInResponse.flow`), a bearer
 * secret. The web owns its name; it lives as long as a flow does.
 */
export const FLOW_COOKIE = '__Host-airi_flow';

/** The browser binding of an upstream authorization, named by `proto/auth/edge/upstream.proto`. */
export const UPSTREAM_COOKIE = '__Host-airi_upstream';

/** How long a flow, and an upstream authorization, live: ten minutes. */
const FLOW_MAX_AGE = 600;

const FLOW_TOKEN = /^flw_[A-Za-z0-9_-]{43}$/;

/** Where an upstream provider sends the browser back to, with `?upstream=<outcome>`. */
export const UPSTREAM_LANDING = '/sign-in/upstream';

const COOKIE = { path: '/', httpOnly: true, secure: true, sameSite: 'lax', maxAge: FLOW_MAX_AGE } as const;

/** The flow the browser holds, if any. */
export function flowOf(cookies: Cookies): string | null {
	const flow = cookies.get(FLOW_COOKIE);
	return flow !== undefined && FLOW_TOKEN.test(flow) ? flow : null;
}

export function setFlow(cookies: Cookies, flow: string) {
	cookies.set(FLOW_COOKIE, flow, COOKIE);
}

export function clearFlow(cookies: Cookies) {
	// `__Host-` needs `Secure` and `Path=/` on the removal too.
	cookies.delete(FLOW_COOKIE, { path: '/', secure: true });
}

export function setUpstreamBinding(cookies: Cookies, binding: string) {
	cookies.set(UPSTREAM_COOKIE, binding, COOKIE);
}

/** The gRPC status of a failed call; `undefined` for any other failure. */
export function statusOf(e: unknown): Status | undefined {
	return e instanceof ClientError ? e.code : undefined;
}

/** The page that renders `step`. */
export function pageOf(step: SignInStep | undefined): string {
	switch (step?.kind) {
		case SignInStepKind.SECOND_FACTOR:
			return '/sign-in/second-factor';
		case SignInStepKind.COMPLETE:
			return '/sign-in/complete';
		default:
			return '/sign-in/method';
	}
}

/** The flow ran out or was used: begin again. */
export function flowExpired(cookies: Cookies): never {
	clearFlow(cookies);
	redirect(303, `${SIGN_IN_PAGE}?expired=1`);
}

/** Go where `step` says: sign in at `COMPLETE`, else the step's page. */
export async function continueFlow(event: RequestEvent, flow: string, step: SignInStep | undefined): Promise<never> {
	if (step?.kind === SignInStepKind.COMPLETE) return completeSignIn(event, flow);
	redirect(303, pageOf(step));
}

/** Finish `flow`: keep the new session, and go where the flow began for. */
export async function completeSignIn(event: RequestEvent, flow: string): Promise<never> {
	const signIn = event.locals.grpc.edge(SignInServiceDefinition);
	let completed: CompleteSignInResponse;
	try {
		completed = await signIn.completeSignIn({ flow });
	} catch (e) {
		switch (statusOf(e)) {
			case Status.PERMISSION_DENIED:
				clearFlow(event.cookies);
				error(403, m.sign_in_refused());
			case Status.NOT_FOUND:
				flowExpired(event.cookies);
			case Status.FAILED_PRECONDITION: {
				// Not at COMPLETE yet: show the step it is at.
				const { step } = await signIn.getSignInStep({ flow });
				redirect(303, pageOf(step));
			}
			default:
				throw e;
		}
	}
	if (completed.sessionToken !== undefined) {
		setSessionCookie(event.cookies, completed.sessionToken, completed.sessionExpiresAt);
	}
	clearFlow(event.cookies);
	redirect(303, completed.returnTo ?? '/account');
}

/**
 * The failure a flow action shows for a refusal it expects; anything else
 * is the request's. `wait` is the call's {@link RetryAfter}.
 */
export function refusal(e: unknown, wait: RetryAfter, cookies: Cookies): ActionFailure<FormError> {
	switch (statusOf(e)) {
		case Status.RESOURCE_EXHAUSTED:
			return fail(429, { error: 'rate_limited', retryAfter: wait.seconds });
		case Status.NOT_FOUND:
			flowExpired(cookies);
		case Status.INVALID_ARGUMENT:
			return fail(400, { error: 'invalid' });
		case Status.FAILED_PRECONDITION:
			return fail(409, { error: 'rejected' });
		default:
			throw e;
	}
}

/** A text field of a submitted form; `''` when it is missing. */
export function field(data: FormData, name: string): string {
	const value = data.get(name);
	return typeof value === 'string' ? value : '';
}

/** Begin a passkey sign-in in `flow`: the options for `navigator.credentials.get()`. */
export async function passkeyOptions(event: RequestEvent, flow: string) {
	try {
		const { options } = await event.locals.grpc.edge(PasskeySignInServiceDefinition).startPasskeySignIn({ flow });
		return { options };
	} catch (e) {
		return refusal(e, new RetryAfter(), event.cookies);
	}
}

/** Finish it with the browser's `credential`, and go on. */
export async function passkeyFinish(event: RequestEvent, flow: string, credential: string) {
	if (credential === '') return fail(400, { error: 'passkey_failed' } satisfies FormError);
	return reportFactor(event, flow, (options) =>
		event.locals.grpc.edge(PasskeySignInServiceDefinition).finishPasskeySignIn({ flow, credential }, options)
	);
}

/**
 * Check one credential with `check`, which calls the method's RPC with
 * `options`, and go where the flow goes next; a credential that didn't
 * count is `rejected`. A failed call is the {@link refusal}, or what
 * `refused` makes of it.
 */
export async function reportFactor(
	event: RequestEvent,
	flow: string,
	check: (options: RetryAfter['options']) => Promise<{ accepted: boolean; step?: SignInStep | undefined }>,
	refused: (e: unknown, wait: RetryAfter) => ActionFailure<FormError> = (e, wait) =>
		refusal(e, wait, event.cookies)
) {
	const wait = new RetryAfter();
	let reply;
	try {
		reply = await check(wait.options);
	} catch (e) {
		return refused(e, wait);
	}
	if (!reply.accepted) return fail(400, { error: 'rejected' } satisfies FormError);
	return continueFlow(event, flow, reply.step);
}

/** The flow an action works on; without one, the visitor begins again. */
export function heldFlow(cookies: Cookies): string {
	return flowOf(cookies) ?? flowExpired(cookies);
}

/** A sign-in method, as the pages name it. */
export type MethodName = 'password' | 'totp' | 'recovery_code' | 'passkey' | 'email_code' | 'magic_link' | 'upstream';

const METHOD_NAMES: Partial<Record<AuthMethod, MethodName>> = {
	[AuthMethod.PASSWORD]: 'password',
	[AuthMethod.TOTP]: 'totp',
	[AuthMethod.RECOVERY_CODE]: 'recovery_code',
	[AuthMethod.PASSKEY]: 'passkey',
	[AuthMethod.EMAIL_CODE]: 'email_code',
	[AuthMethod.MAGIC_LINK]: 'magic_link',
	[AuthMethod.UPSTREAM]: 'upstream'
};

/** The names of `methods`, in their order. */
export function methodNames(methods: AuthMethod[]): MethodName[] {
	return methods.flatMap((method) => METHOD_NAMES[method] ?? []);
}

/**
 * The held flow at a step of `kind`, for the page that renders it; any
 * other step goes to its own page.
 */
export async function stepPage(event: RequestEvent, kind: SignInStepKind) {
	const flow = flowOf(event.cookies);
	if (flow === null) redirect(303, SIGN_IN_PAGE);
	let step: SignInStep | undefined;
	try {
		({ step } = await event.locals.grpc.edge(SignInServiceDefinition).getSignInStep({ flow }));
	} catch (e) {
		if (statusOf(e) === Status.NOT_FOUND) flowExpired(event.cookies);
		throw e;
	}
	if (step === undefined || step.kind !== kind) redirect(303, pageOf(step));
	return offered(event, methodNames(step.methods));
}

/**
 * The `methods` a page shows, and the providers to show for `upstream`;
 * `upstream` without an enabled provider is no choice, so it isn't shown.
 */
export async function offered(event: RequestEvent, methods: MethodName[]) {
	const providers = methods.includes('upstream') ? await signInProviders(event) : [];
	return {
		methods: providers.length > 0 ? methods : methods.filter((method) => method !== 'upstream'),
		providers
	};
}

/** Send the browser to `provider` for `flow`. */
export async function upstreamBegin(event: RequestEvent, flow: string, provider: string) {
	if (provider === '') return fail(400, { error: 'invalid' } satisfies FormError);
	const wait = new RetryAfter();
	let authorization: UpstreamAuthorization;
	try {
		authorization = await event.locals.grpc
			.edge(UpstreamSignInServiceDefinition)
			.beginUpstreamSignIn({ flow, providerId: provider, returnTo: UPSTREAM_LANDING }, wait.options);
	} catch (e) {
		return refusal(e, wait, event.cookies);
	}
	setUpstreamBinding(event.cookies, authorization.binding);
	// The provider's authorization endpoint, as app-server built it.
	redirect(303, authorization.url, { external: true });
}

/** The enabled upstream providers, to offer as buttons. */
export async function signInProviders(event: RequestEvent) {
	const { providers } = await event.locals.grpc.edge(UpstreamSignInServiceDefinition).listSignInProviders({});
	return providers.map(({ id, displayName }) => ({ id, displayName }));
}
