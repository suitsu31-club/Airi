import { RoleKind, RoleServiceDefinition, Scope } from 'app-protobuf/membership/api/role';
import {
	allowed,
	attempt,
	BAD_WINDOW,
	memberByUsername,
	NO_SUCH_MEMBER,
	pageOf,
	required,
	subjectOf,
	subjectViews,
	windowOf
} from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

/**
 * The group roles held in the group by its direct members, and the
 * organization roles the group holds for its members. The latter need
 * `membership.roles.read`: `null` without it.
 */
export const load: PageServerLoad = async ({ locals, params, url }) => {
	const roles = locals.grpc.api(RoleServiceDefinition);
	const [groupGrants, organizationGrants, roleList] = await Promise.all([
		required(roles.listGroupGrants({ groupId: params.id, page: pageOf(url) })),
		allowed(roles.listOrganizationGrants({ groupId: params.id, page: pageOf(url, 'org_page') })),
		allowed(roles.listRoles({}))
	]);
	const subjects = await subjectViews(
		locals.grpc,
		groupGrants.grants.map(({ subject }) => subject)
	);
	const roleNames = new Map(roleList?.roles.map(({ id, name }) => [id, name]));
	// Only a member holds `root` or `secret`; a group never does.
	const rolesOf = (scope: Scope) =>
		roleList?.roles
			.filter((role) => role.scope === scope && role.kind !== RoleKind.ROOT && role.kind !== RoleKind.SECRET)
			.map(({ id, name }) => ({ id, name })) ?? [];
	return {
		groupGrants: groupGrants.grants.map(({ id, roleId, window }, i) => ({
			id,
			roleId,
			roleName: roleNames.get(roleId) ?? roleId,
			subject: subjects[i],
			window
		})),
		nextGroupPage: groupGrants.nextPageToken || null,
		organizationGrants:
			organizationGrants?.grants.map(({ id, roleId, window }) => ({
				id,
				roleId,
				roleName: roleNames.get(roleId) ?? roleId,
				window
			})) ?? null,
		nextOrganizationPage: organizationGrants?.nextPageToken || null,
		groupRoles: rolesOf(Scope.GROUP),
		organizationRoles: rolesOf(Scope.ORGANIZATION)
	};
};

export const actions = {
	/** Grant a group role in the group to the direct member named `username`. */
	grant_group: async ({ locals, params, request }) => {
		const data = await request.formData();
		const window = windowOf(data);
		if (window === null) return BAD_WINDOW();
		return attempt(async () => {
			const member = await memberByUsername(locals.grpc, field(data, 'username'));
			if (member === null) return NO_SUCH_MEMBER();
			await locals.grpc.api(RoleServiceDefinition).grantGroupRole({
				roleId: field(data, 'role_id'),
				groupId: params.id,
				subject: { memberId: member.id },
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
