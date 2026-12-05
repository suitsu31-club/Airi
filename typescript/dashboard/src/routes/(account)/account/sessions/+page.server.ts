import { error, redirect } from '@sveltejs/kit';
import { SessionServiceDefinition } from 'app-protobuf/auth/api/session';
import { SESSION_COOKIE, SIGN_IN_PAGE } from '#lib/server/session.js';
import { field } from '#lib/server/sign-in.js';
import { guarded } from '#lib/server/step-up.js';
import { deviceOf } from '#lib/user-agent.js';
import type { Actions, PageServerLoad } from './$types';

/** Where the member is signed in. */
export const load: PageServerLoad = async ({ locals }) => {
	if (locals.member === null) error(401, 'Not signed in');
	const { sessions } = await locals.grpc.api(SessionServiceDefinition).listSessions({});
	return {
		sessions: sessions.map((session) => ({
			id: session.id,
			device: deviceOf(session.userAgent),
			ip: session.ip ?? null,
			lastSeenAt: session.lastSeenAt ?? null,
			createdAt: session.createdAt ?? null,
			current: session.current
		}))
	};
};

export const actions = {
	revoke: async (event) => {
		const data = await event.request.formData();
		const sessionId = field(data, 'session_id');
		const revoked = await guarded(event, async () => {
			await event.locals.grpc.api(SessionServiceDefinition).revokeSession({ sessionId });
			return { done: 'revoked' as const };
		});
		if ('done' in revoked && field(data, 'current') === 'true') {
			// `__Host-` needs `Secure` and `Path=/` on the removal too.
			event.cookies.delete(SESSION_COOKIE, { path: '/', secure: true });
			redirect(303, SIGN_IN_PAGE);
		}
		return revoked;
	},
	revoke_others: (event) =>
		guarded(event, async () => {
			const { revoked } = await event.locals.grpc.api(SessionServiceDefinition).revokeOtherSessions({});
			return { revoked };
		})
} satisfies Actions;
