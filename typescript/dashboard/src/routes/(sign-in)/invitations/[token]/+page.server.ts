import { error, fail, redirect } from '@sveltejs/kit';
import { SignInServiceDefinition } from 'app-protobuf/auth/edge/sign_in';
import { InvitationKind } from 'app-protobuf/membership/api/invitation';
import {
	InvitationServiceDefinition,
	type InspectInvitationResponse
} from 'app-protobuf/membership/edge/invitation';
import { RetryAfter, Status } from 'grpc-client';
import { formErrorMessage, type FormError } from '#lib/form-error.js';
import { m } from '#lib/paraglide/messages.js';
import { setFlow, statusOf } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

/**
 * An invitation link. Rendering it only inspects the invitation: a public
 * one creates a member on every redeem, so only accepting redeems it.
 */
export const load: PageServerLoad = async ({ locals, params }) => {
	const wait = new RetryAfter();
	let invitation: InspectInvitationResponse;
	try {
		invitation = await locals.grpc
			.edge(InvitationServiceDefinition)
			.inspectInvitation({ token: params.token }, wait.options);
	} catch (e) {
		switch (statusOf(e)) {
			case Status.NOT_FOUND:
				error(404, m.invitation_unavailable());
			case Status.RESOURCE_EXHAUSTED:
				error(429, formErrorMessage({ error: 'rate_limited', retryAfter: wait.seconds }));
			default:
				throw e;
		}
	}
	return {
		public: invitation.kind === InvitationKind.PUBLIC,
		inviterName: invitation.inviterName ?? null,
		groupName: invitation.groupName ?? null,
		username: invitation.username ?? null,
		displayName: invitation.displayName ?? null,
		expiresAt: invitation.expiresAt?.toISOString() ?? null,
		signedInAs: locals.member === null ? null : locals.member.displayName || locals.member.username || ''
	};
};

export const actions = {
	/** Redeem the invitation, and enrol the member it hands over. */
	accept: async ({ cookies, locals, params }) => {
		const wait = new RetryAfter();
		let flow: string;
		try {
			const { memberId } = await locals.grpc
				.edge(InvitationServiceDefinition)
				.redeemInvitation({ token: params.token }, wait.options);
			({ flow } = await locals.grpc
				.edge(SignInServiceDefinition)
				.startEnrolment({ memberId, returnTo: '/account' }, wait.options));
		} catch (e) {
			switch (statusOf(e)) {
				case Status.NOT_FOUND:
				case Status.INVALID_ARGUMENT:
					error(404, m.invitation_unavailable());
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
