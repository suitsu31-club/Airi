/**
 * Step-up: an `api` call that needs a recent authentication fails until the
 * member proves who they are again, after which they come back to the page.
 */
import type { ActionFailure, RequestEvent } from '@sveltejs/kit';
import { SignInServiceDefinition } from 'app-protobuf/auth/edge/sign_in';
import { ClientError, Status } from 'grpc-client';
import type { FormError } from '#lib/form-error.js';
import { refused } from '#lib/server/admin.js';
import { continueFlow, setFlow } from '#lib/server/sign-in.js';

/** The message app-server gives FAILED_PRECONDITION when a recent authentication is missing (`modules/base/src/error.rs`). */
export const STEP_UP_REQUIRED = 'step-up required';

/** Whether `e` is app-server asking for a recent authentication. */
export function needsStepUp(e: unknown): boolean {
	return e instanceof ClientError && e.code === Status.FAILED_PRECONDITION && e.details === STEP_UP_REQUIRED;
}

/** Begin a step-up that returns to this page. */
export async function stepUp(event: RequestEvent): Promise<never> {
	const { flow, step } = await event.locals.grpc
		.edge(SignInServiceDefinition)
		.startStepUp({ returnTo: event.url.pathname });
	if (!flow) throw new Error('StartStepUp returned no flow');
	setFlow(event.cookies, flow);
	return continueFlow(event, flow, step);
}

/** As `attempt`, but a missing recent authentication sends the member to prove it, then back here. */
export async function guarded<T>(
	event: RequestEvent,
	call: () => Promise<T>,
	refuse: (e: unknown) => ActionFailure<FormError> = refused
): Promise<T | ActionFailure<FormError>> {
	try {
		return await call();
	} catch (e) {
		if (needsStepUp(e)) return stepUp(event);
		return refuse(e);
	}
}
