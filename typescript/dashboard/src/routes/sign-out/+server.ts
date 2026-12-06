import { redirect } from '@sveltejs/kit';
import { endSession, SIGN_IN_PAGE } from '#lib/server/session.js';
import type { RequestHandler } from './$types';

/** Sign out, and go to the sign-in page. */
export const POST: RequestHandler = async ({ locals, cookies }) => {
	await endSession(locals, cookies);
	redirect(303, SIGN_IN_PAGE);
};
