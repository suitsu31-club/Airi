import { GroupServiceDefinition } from 'app-protobuf/membership/api/group';
import { JoinRequestServiceDefinition, type JoinRequest } from 'app-protobuf/membership/api/join_request';
import { allowed, attempt, BAD_WINDOW, PAGE_SIZE, pageOf, required, windowOf } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

function requestView(request: JoinRequest) {
	return {
		memberId: request.memberId,
		name: request.displayName || request.username || request.memberId,
		createdAt: request.createdAt ?? null,
		expiresAt: request.expiresAt ?? null
	};
}

/**
 * The pending requests of `?group=`, a page at a time. Without it, those of
 * every group that accepts requests and whose requests the member may
 * decide; a group that stopped accepting them is reached from its page.
 * The requests stream in after the page.
 */
export const load: PageServerLoad = async ({ locals, url }) => {
	const joinRequests = locals.grpc.api(JoinRequestServiceDefinition);
	const groupId = url.searchParams.get('group');
	if (groupId) {
		const group = await required(locals.grpc.api(GroupServiceDefinition).getGroup({ groupId }));
		return {
			group: { id: group.id, name: group.name },
			listing: required(joinRequests.listGroupJoinRequests({ groupId, page: pageOf(url) })).then((listed) => ({
				groups: [{ id: group.id, name: group.name, requests: listed.requests.map(requestView), more: false }],
				nextPage: listed.nextPageToken || null
			}))
		};
	}
	return {
		group: null,
		listing: required(joinRequests.listJoinableGroups({ page: pageOf(url) })).then(async (joinable) => {
			const lists = await Promise.all(
				joinable.groups.map(({ id }) =>
					allowed(joinRequests.listGroupJoinRequests({ groupId: id, page: { pageSize: PAGE_SIZE, pageToken: '' } }))
				)
			);
			return {
				groups: joinable.groups.flatMap(({ id, name }, i) => {
					const list = lists[i];
					if (list === null || list.requests.length === 0) return [];
					return [{ id, name, requests: list.requests.map(requestView), more: list.nextPageToken !== '' }];
				}),
				nextPage: joinable.nextPageToken || null
			};
		})
	};
};

export const actions = {
	/** The member becomes a direct member of the group within the window. */
	approve: async ({ locals, request }) => {
		const data = await request.formData();
		const window = windowOf(data);
		if (window === null) return BAD_WINDOW();
		return attempt(async () => {
			const approved = await locals.grpc.api(JoinRequestServiceDefinition).approveJoinRequest({
				groupId: field(data, 'group_id'),
				memberId: field(data, 'member_id'),
				window
			});
			return { approved: approved.displayName || approved.username || approved.memberId };
		});
	},
	reject: async ({ locals, request }) => {
		const data = await request.formData();
		return attempt(async () => {
			const rejected = await locals.grpc
				.api(JoinRequestServiceDefinition)
				.rejectJoinRequest({ groupId: field(data, 'group_id'), memberId: field(data, 'member_id') });
			return { rejected: rejected.displayName || rejected.username || rejected.memberId };
		});
	}
} satisfies Actions;
