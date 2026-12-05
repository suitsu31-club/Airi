import type { LayoutServerLoad } from './$types';

export const load: LayoutServerLoad = ({ locals }) => ({
	site: { name: locals.site.siteName, description: locals.site.siteDescription }
});
