import { redirect } from '@sveltejs/kit';
import { GroupServiceDefinition, type Group } from 'app-protobuf/membership/api/group';
import { optional, refused } from '#lib/server/admin.js';
import { treePage } from '#lib/server/groups.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

/** The top of the tree of groups the member may read, streamed after the page; the tree opens from there. */
export const load: PageServerLoad = ({ locals, url }) => ({
	roots: treePage(locals, null, url.searchParams.get('page') ?? '')
});

export const actions = {
	/** Create a group: at the top level, or under `parent_id`. Group pages post here too. */
	create: async ({ locals, request }) => {
		const data = await request.formData();
		let created: Group;
		try {
			created = await locals.grpc.api(GroupServiceDefinition).createGroup({
				parentId: optional(data, 'parent_id'),
				slug: field(data, 'slug').trim(),
				name: field(data, 'name').trim(),
				description: field(data, 'description').trim()
			});
		} catch (e) {
			return refused(e);
		}
		redirect(303, `/admin/groups/${created.id}`);
	}
} satisfies Actions;
