import { error, fail } from '@sveltejs/kit';
import { GroupServiceDefinition } from 'app-protobuf/membership/api/group';
import { JoinRequestServiceDefinition, JoinRequestState } from 'app-protobuf/membership/api/join_request';
import { RoleServiceDefinition } from 'app-protobuf/membership/api/role';
import { RetryAfter, Status } from 'grpc-client';
import type { FormError } from '#lib/form-error.js';
import { field, statusOf } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

const STATES = {
	[JoinRequestState.PENDING]: 'pending',
	[JoinRequestState.APPROVED]: 'approved',
	[JoinRequestState.REJECTED]: 'rejected',
	[JoinRequestState.EXPIRED]: 'expired'
} as const satisfies Partial<Record<JoinRequestState, string>>;

/**
 * The member's own groups and roles, the groups that accept join requests,
 * and the member's own requests.
 */
export const load: PageServerLoad = async ({ locals, url }) => {
	if (locals.member === null) error(401, 'Not signed in');
	const subject = { memberId: locals.member.id };
	const joinRequests = locals.grpc.api(JoinRequestServiceDefinition);
	const [joinable, mine, memberships, grants] = await Promise.all([
		joinRequests.listJoinableGroups({ page: { pageSize: 50, pageToken: url.searchParams.get('page') ?? '' } }),
		joinRequests.listMemberJoinRequests({ memberId: locals.member.id, page: { pageSize: 50, pageToken: '' } }),
		locals.grpc.api(GroupServiceDefinition).listSubjectGroups({ subject }),
		locals.grpc.api(RoleServiceDefinition).listSubjectGrants({ subject })
	]);
	return {
		memberships: memberships.direct.map((membership) => ({
			groupId: membership.groupId,
			groupName: membership.groupName ?? membership.groupId,
			window: membership.window
		})),
		roles: [
			...grants.organizationGrants.map((grant) => ({
				id: grant.id,
				roleName: grant.roleName ?? grant.roleId,
				where:
					grant.groupId === undefined
						? { kind: 'organization' as const }
						: { kind: 'through' as const, group: grant.groupName ?? grant.groupId },
				window: grant.window
			})),
			...grants.groupGrants.map((grant) => ({
				id: grant.id,
				roleName: grant.roleName ?? grant.roleId,
				where: { kind: 'in' as const, group: grant.groupName ?? grant.groupId },
				window: grant.window
			}))
		],
		groups: joinable.groups.map(({ id, name, description }) => ({ id, name, description })),
		nextPage: joinable.nextPageToken || null,
		requests: mine.requests.flatMap((request) => {
			const state = STATES[request.state as keyof typeof STATES];
			if (state === undefined) return [];
			return [
				{
					id: request.id,
					groupId: request.groupId,
					groupName: request.groupName,
					state,
					createdAt: request.createdAt ?? null
				}
			];
		})
	};
};

export const actions = {
	request: async ({ locals, request }) => {
		const groupId = field(await request.formData(), 'group_id');
		const wait = new RetryAfter();
		try {
			const submitted = await locals.grpc
				.api(JoinRequestServiceDefinition)
				.submitJoinRequest({ groupId }, wait.options);
			return { requested: submitted.groupName };
		} catch (e) {
			switch (statusOf(e)) {
				case Status.NOT_FOUND:
					return fail(404, { error: 'group_closed' } satisfies FormError);
				case Status.INVALID_ARGUMENT:
					return fail(409, { error: 'already_requested' } satisfies FormError);
				case Status.RESOURCE_EXHAUSTED:
					return fail(429, { error: 'rate_limited', retryAfter: wait.seconds } satisfies FormError);
				default:
					throw e;
			}
		}
	}
} satisfies Actions;
