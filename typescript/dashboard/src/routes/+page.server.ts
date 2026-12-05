import { redirect } from '@sveltejs/kit';
import type { PageServerLoad } from './$types';

/** Home is the account page; signed out, the visitor signs in first. */
export const load: PageServerLoad = () => redirect(307, '/account');
