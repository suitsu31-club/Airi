import { EnrolmentLinkServiceDefinition } from 'app-protobuf/auth/api/enrolment_link';
import { SessionServiceDefinition } from 'app-protobuf/auth/api/session';
import { GroupServiceDefinition } from 'app-protobuf/membership/api/group';
import { MemberServiceDefinition } from 'app-protobuf/membership/api/member';
import { RoleServiceDefinition } from 'app-protobuf/membership/api/role';
import { allowed, attempt, groupNames, memberLabel, memberStateName, required } from '#lib/server/admin.js';
import type { Actions, PageServerLoad } from './$types';

/** The most grants a member page lists of each kind. */
const GRANTS = { pageSize: 200, pageToken: '' };

/**
 * A member, then, streamed after the page, its groups and its grants. Each
 * part the caller may not read (`PERMISSION_DENIED`) is left out: `null`.
 */
export const load: PageServerLoad = async ({ locals, params }) => {
	const member = await required(locals.grpc.api(MemberServiceDefinition).getMember({ memberId: params.id }));
	return {
		member: {
			id: member.id,
			name: memberLabel(member),
			username: member.username ?? null,
			displayName: member.displayName ?? null,
			state: memberStateName(member.state),
			createdAt: member.createdAt ?? null,
			deletedAt: member.deletedAt ?? null,
			contactAddresses: member.contactAddresses.map(({ id, address, verified, isPrimary }) => ({
				id,
				address,
				verified,
				isPrimary
			}))
		},
		access: access(locals, { memberId: params.id })
	};
};

/** The groups `subject` is a direct member of and the roles it holds directly, by name. */
async function access(locals: App.Locals, subject: { memberId: string }) {
	const roles = locals.grpc.api(RoleServiceDefinition);
	const [memberships, organizationGrants, groupGrants, roleList] = await Promise.all([
		allowed(locals.grpc.api(GroupServiceDefinition).listSubjectGroups({ subject })),
		allowed(roles.listOrganizationGrants({ subject, page: GRANTS })),
		allowed(roles.listGroupGrants({ subject, page: GRANTS })),
		allowed(roles.listRoles({}))
	]);
	const groups = await groupNames(locals.grpc, [
		...(memberships?.direct.map(({ groupId }) => groupId) ?? []),
		...(groupGrants?.grants.map(({ groupId }) => groupId) ?? [])
	]);
	const roleNames = new Map(roleList?.roles.map(({ id, name }) => [id, name]));
	return {
		memberships:
			memberships?.direct.map(({ groupId, window }) => ({
				groupId,
				groupName: groups.get(groupId) ?? groupId,
				window
			})) ?? null,
		organizationGrants:
			organizationGrants?.grants.map(({ id, roleId, window }) => ({
				id,
				roleId,
				roleName: roleNames.get(roleId) ?? roleId,
				window
			})) ?? null,
		groupGrants:
			groupGrants?.grants.map(({ id, roleId, groupId, window }) => ({
				id,
				roleId,
				roleName: roleNames.get(roleId) ?? roleId,
				groupId,
				groupName: groups.get(groupId) ?? groupId,
				window
			})) ?? null
	};
}

export const actions = {
	suspend: ({ locals, params }) =>
		attempt(async () => {
			await locals.grpc.api(MemberServiceDefinition).suspendMember({ memberId: params.id });
			return { done: 'suspended' as const };
		}),
	reinstate: ({ locals, params }) =>
		attempt(async () => {
			await locals.grpc.api(MemberServiceDefinition).reinstateMember({ memberId: params.id });
			return { done: 'reinstated' as const };
		}),
	revoke_sessions: ({ locals, params }) =>
		attempt(async () => {
			const { revoked } = await locals.grpc
				.api(SessionServiceDefinition)
				.revokeMemberSessions({ memberId: params.id });
			return { revoked };
		}),
	/** A link for the invited member to enrol its first credential; shown in this response only. */
	enrolment_link: ({ locals, params }) =>
		attempt(async () => {
			const { link, expiresAt } = await locals.grpc
				.api(EnrolmentLinkServiceDefinition)
				.issueEnrolmentLink({ memberId: params.id });
			return { link, expiresAt: expiresAt ?? null };
		})
} satisfies Actions;
