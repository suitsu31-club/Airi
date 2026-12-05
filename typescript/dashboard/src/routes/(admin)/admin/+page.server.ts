import { error, redirect } from '@sveltejs/kit';
import { ADMIN_SECTIONS, canOpen } from '#lib/abilities.js';
import { m } from '#lib/paraglide/messages.js';
import type { PageServerLoad } from './$types';

/** The first admin page the member may open. */
export const load: PageServerLoad = async ({ parent }) => {
	const { abilities } = await parent();
	const section = ADMIN_SECTIONS.find((candidate) => canOpen(abilities, candidate));
	if (section === undefined) error(403, m.admin_nothing());
	redirect(307, `/admin/${section}`);
};
