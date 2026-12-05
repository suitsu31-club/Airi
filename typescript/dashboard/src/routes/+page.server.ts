import { redirect } from '@sveltejs/kit';
import { UPSTREAM_LANDING } from '#lib/server/sign-in.js';
import type { PageServerLoad } from './$types';

/**
 * Home is the account page; signed out, the visitor signs in first. An
 * upstream callback that could name no page to return to lands here with
 * `?upstream=<outcome>`, which the upstream landing page explains.
 */
export const load: PageServerLoad = ({ url }) => {
	if (url.searchParams.has('upstream')) redirect(307, UPSTREAM_LANDING + url.search);
	redirect(307, '/account');
};
