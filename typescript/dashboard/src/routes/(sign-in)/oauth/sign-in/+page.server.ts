import { redirect } from '@sveltejs/kit';
import { continuePage, requestOf, signInPage } from '#lib/server/oauth.js';
import type { PageServerLoad } from './$types';

/**
 * Where app-server sends a request that needs a sign-in. It may not have
 * seen the member's session: browsers leave the session cookie out of a
 * request another site posts (`SameSite=Lax`), as a SAML service provider
 * may. So a signed-in member goes on with the request first, and the
 * continue page shows the form if app-server still asks for a sign-in.
 */
export const load: PageServerLoad = ({ locals, url }) => {
	const request = requestOf(url);
	redirect(303, locals.member === null ? signInPage(request) : continuePage(request));
};
