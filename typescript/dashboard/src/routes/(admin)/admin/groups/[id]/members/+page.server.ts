import { GroupServiceDefinition } from 'app-protobuf/membership/api/group';
import {
	attempt,
	BAD_WINDOW,
	namedSubject,
	NO_SUCH_MEMBER,
	pageOf,
	required,
	subjectOf,
	windowOf
} from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import { candidate } from '../candidate.js';
import type { Actions, PageServerLoad } from './$types';

/** The group's direct members, with their windows, streamed after the page. */
export const load: PageServerLoad = ({ locals, params, url }) => ({
	listing: required(
		locals.grpc.api(GroupServiceDefinition).listGroupMembers({ groupId: params.id, page: pageOf(url) })
	).then((listed) => ({
		memberships: listed.memberships.map(({ subject, username, displayName, window, createdAt }) => ({
			subject: namedSubject(subject, username, displayName),
			window,
			createdAt: createdAt ?? null
		})),
		nextPage: listed.nextPageToken || null
	}))
});

export const actions = {
	/** Add the member named `username`. */
	add: async ({ locals, params, request }) => {
		const data = await request.formData();
		const window = windowOf(data);
		if (window === null) return BAD_WINDOW();
		return attempt(async () => {
			const member = await candidate(locals, params.id, field(data, 'username'));
			if (member === null) return NO_SUCH_MEMBER();
			await locals.grpc
				.api(GroupServiceDefinition)
				.addGroupMember({ groupId: params.id, subject: { memberId: member.memberId }, window });
			return { done: 'added' as const };
		});
	},
	set_window: async ({ locals, params, request }) => {
		const data = await request.formData();
		const window = windowOf(data);
		if (window === null) return BAD_WINDOW();
		return attempt(async () => {
			await locals.grpc
				.api(GroupServiceDefinition)
				.setGroupMembershipWindow({ groupId: params.id, subject: subjectOf(data), window });
			return { done: 'window' as const };
		});
	},
	remove: async ({ locals, params, request }) => {
		const data = await request.formData();
		return attempt(async () => {
			await locals.grpc
				.api(GroupServiceDefinition)
				.removeGroupMember({ groupId: params.id, subject: subjectOf(data) });
			return { done: 'removed' as const };
		});
	}
} satisfies Actions;
