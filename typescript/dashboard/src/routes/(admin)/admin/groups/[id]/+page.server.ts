import { redirect } from '@sveltejs/kit';
import { GroupServiceDefinition } from 'app-protobuf/membership/api/group';
import { attempt, optional, pageOf, refused, required } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

/** The groups right under the group, streamed after the page. */
export const load: PageServerLoad = ({ locals, params, url }) => ({
	subgroups: required(
		locals.grpc.api(GroupServiceDefinition).listGroups({ parentId: params.id, page: pageOf(url) })
	).then((listed) => ({
		groups: listed.groups.map(({ id, name, slug }) => ({ id, name, slug })),
		nextPage: listed.nextPageToken || null
	}))
});

export const actions = {
	update: async ({ locals, params, request }) => {
		const data = await request.formData();
		return attempt(async () => {
			await locals.grpc.api(GroupServiceDefinition).updateGroup({
				groupId: params.id,
				name: field(data, 'name').trim(),
				slug: field(data, 'slug').trim(),
				description: field(data, 'description').trim(),
				acceptsJoinRequests: data.has('accepts_join_requests')
			});
			return { done: 'updated' as const };
		});
	},
	/** Move the group under `parent_id`; empty moves it to the top level. */
	move: async ({ locals, params, request }) => {
		const newParentId = optional(await request.formData(), 'parent_id');
		return attempt(async () => {
			await locals.grpc.api(GroupServiceDefinition).moveGroup({ groupId: params.id, newParentId });
			return { done: 'moved' as const };
		});
	},
	/** Delete the group, then show the group above it. */
	delete: async ({ locals, params }) => {
		const groups = locals.grpc.api(GroupServiceDefinition);
		let parentId: string | undefined;
		try {
			({ parentId } = await groups.getGroup({ groupId: params.id }));
			await groups.deleteGroup({ groupId: params.id });
		} catch (e) {
			return refused(e);
		}
		redirect(303, parentId === undefined ? '/admin/groups' : `/admin/groups/${parentId}`);
	}
} satisfies Actions;
