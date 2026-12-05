import { redirect } from '@sveltejs/kit';
import { SessionServiceDefinition } from 'app-protobuf/auth/api/session';
import { clearSessionCookie, SIGN_IN_PAGE } from '#lib/server/session.js';
import type { RequestHandler } from './$types';

/**
 * Sign out: end this browser's session in app-server, forget its cookie,
 * and go to the sign-in page. Signed out already, only the last two.
 */
export const POST: RequestHandler = async ({ locals, cookies }) => {
	if (locals.member !== null) {
		const sessions = locals.grpc.api(SessionServiceDefinition);
		const current = (await sessions.listSessions({})).sessions.find((session) => session.current);
		if (current !== undefined) await sessions.revokeSession({ sessionId: current.id });
	}
	clearSessionCookie(cookies);
	redirect(303, SIGN_IN_PAGE);
};
