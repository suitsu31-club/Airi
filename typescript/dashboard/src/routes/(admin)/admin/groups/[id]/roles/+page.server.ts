import { RoleKind, RoleServiceDefinition, Scope } from 'app-protobuf/membership/api/role';
import {
	allowed,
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

/**
 * The roles the group's forms grant, then, streamed after the page, the
 * group roles held in the group by its direct members and the organization
 * roles the group holds for its members. The latter need
 * `membership.roles.read`: `null` without it.
 */
export const load: PageServerLoad = async ({ locals, params, url }) => {
	const roles = locals.grpc.api(RoleServiceDefinition);
	const [roleList, grantable] = await Promise.all([
		allowed(roles.listRoles({})),
		allowed(roles.listGrantableGroupRoles({ groupId: params.id }))
	]);
	const roleNames = new Map(roleList?.roles.map(({ id, name }) => [id, name]));
	return {
		groupGrants: required(roles.listGroupGrants({ groupId: params.id, page: pageOf(url) })).then((listed) => ({
			grants: listed.grants.map(({ id, roleId, roleName, subject, username, displayName, window }) => ({
				id,
				roleId,
				roleName: roleName ?? roleId,
				subject: namedSubject(subject, username, displayName),
				window
			})),
			nextPage: listed.nextPageToken || null
		})),
		organizationGrants: allowed(
			roles.listOrganizationGrants({ groupId: params.id, page: pageOf(url, 'org_page') })
		).then((listed) =>
			listed === null
				? null
				: {
						grants: listed.grants.map(({ id, roleId, window }) => ({
							id,
							roleId,
							roleName: roleNames.get(roleId) ?? roleId,
							window
						})),
						nextPage: listed.nextPageToken || null
					}
		),
		groupRoles: grantable?.roles.map(({ id, name }) => ({ id, name })) ?? [],
		// Only a member holds `root` or `secret`; a group never does.
		organizationRoles:
			roleList?.roles
				.filter(
					(role) =>
						role.scope === Scope.ORGANIZATION && role.kind !== RoleKind.ROOT && role.kind !== RoleKind.SECRET
				)
				.map(({ id, name }) => ({ id, name })) ?? []
	};
};

export const actions = {
	/** Grant a group role in the group to the direct member named `username`. */
	grant_group: async ({ locals, params, request }) => {
		const data = await request.formData();
		const window = windowOf(data);
		if (window === null) return BAD_WINDOW();
		return attempt(async () => {
			const member = await candidate(locals, params.id, field(data, 'username'));
			if (member === null) return NO_SUCH_MEMBER();
			await locals.grpc.api(RoleServiceDefinition).grantGroupRole({
				roleId: field(data, 'role_id'),
				groupId: params.id,
				subject: { memberId: member.memberId },
				window
			});
			return { done: 'granted' as const };
		});
	},
	group_window: async ({ locals, params, request }) => {
		const data = await request.formData();
		const window = windowOf(data);
		if (window === null) return BAD_WINDOW();
		return attempt(async () => {
			await locals.grpc.api(RoleServiceDefinition).setGroupGrantWindow({
				roleId: field(data, 'role_id'),
				groupId: params.id,
				subject: subjectOf(data),
				window
			});
			return { done: 'window' as const };
		});
	},
	revoke_group: async ({ locals, params, request }) => {
		const data = await request.formData();
		return attempt(async () => {
			await locals.grpc.api(RoleServiceDefinition).revokeGroupRole({
				roleId: field(data, 'role_id'),
				groupId: params.id,
				subject: subjectOf(data)
			});
			return { done: 'revoked' as const };
		});
	},
	/** Grant an organization role to the group, reaching its members and those of the groups under it. */
	grant_organization: async ({ locals, params, request }) => {
		const data = await request.formData();
		const window = windowOf(data);
		if (window === null) return BAD_WINDOW();
		return attempt(async () => {
			await locals.grpc
				.api(RoleServiceDefinition)
				.grantOrganizationRole({ roleId: field(data, 'role_id'), groupId: params.id, window });
			return { done: 'granted' as const };
		});
	},
	organization_window: async ({ locals, params, request }) => {
		const data = await request.formData();
		const window = windowOf(data);
		if (window === null) return BAD_WINDOW();
		return attempt(async () => {
			await locals.grpc
				.api(RoleServiceDefinition)
				.setOrganizationGrantWindow({ roleId: field(data, 'role_id'), groupId: params.id, window });
			return { done: 'window' as const };
		});
	},
	revoke_organization: async ({ locals, params, request }) => {
		const data = await request.formData();
		return attempt(async () => {
			await locals.grpc
				.api(RoleServiceDefinition)
				.revokeOrganizationRole({ roleId: field(data, 'role_id'), groupId: params.id });
			return { done: 'revoked' as const };
		});
	}
} satisfies Actions;
