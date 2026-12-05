import { fail, redirect } from '@sveltejs/kit';
import type { Subject } from 'app-protobuf/membership/api/common';
import { RoleKind, RoleServiceDefinition, Scope } from 'app-protobuf/membership/api/role';
import type { FormError } from '#lib/form-error.js';
import {
	allowed,
	attempt,
	BAD_WINDOW,
	groupNames,
	memberByUsername,
	NO_SUCH_MEMBER,
	pageOf,
	refused,
	required,
	subjectOf,
	subjectViews,
	windowOf
} from '#lib/server/admin.js';
import { scopeName } from '#lib/server/roles.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

/**
 * A role, the permissions of its scope, and, for an organization role, who
 * holds it. Group roles are held in groups: each group's page lists them.
 */
export const load: PageServerLoad = async ({ locals, params, url }) => {
	const roles = locals.grpc.api(RoleServiceDefinition);
	const [role, { permissions }] = await Promise.all([
		required(roles.getRole({ roleId: params.id })),
		required(roles.listPermissions({}))
	]);
	const listed =
		role.scope === Scope.ORGANIZATION
			? await allowed(roles.listOrganizationGrants({ roleId: role.id, page: pageOf(url) }))
			: null;
	const grantList = listed?.grants ?? [];
	const [subjects, groups] = await Promise.all([
		subjectViews(
			locals.grpc,
			grantList.map(({ subject }) => subject)
		),
		groupNames(
			locals.grpc,
			grantList.flatMap(({ groupId }) => groupId ?? [])
		)
	]);
	return {
		role: {
			id: role.id,
			name: role.name,
			description: role.description,
			scope: scopeName(role.scope),
			editable: role.kind === RoleKind.CUSTOM,
			/** Held only by members, and without an end: `root` and `secret`. */
			privileged: role.kind === RoleKind.ROOT || role.kind === RoleKind.SECRET,
			permissions: role.permissions
		},
		permissions: permissions
			.filter((permission) => permission.scope === role.scope)
			.map(({ name, description }) => ({ name, description })),
		grants:
			listed === null
				? null
				: grantList.map(({ id, groupId, window }, i) => ({
						id,
						holder:
							groupId === undefined
								? subjects[i]
								: { kind: 'group' as const, id: groupId, name: groups.get(groupId) ?? groupId },
						window
					})),
		nextPage: listed?.nextPageToken || null
	};
};

/** The holder a form's `subject_kind` and `subject_id` name: a group, or a subject. */
function holderOf(data: FormData): { groupId: string } | { subject: Subject } {
	return field(data, 'subject_kind') === 'group' ? { groupId: field(data, 'subject_id') } : { subject: subjectOf(data) };
}

export const actions = {
	update: async ({ locals, params, request }) => {
		const data = await request.formData();
		return attempt(async () => {
			await locals.grpc.api(RoleServiceDefinition).updateRole({
				roleId: params.id,
				name: field(data, 'name').trim(),
				description: field(data, 'description').trim(),
				permissions: data.getAll('permissions').filter((name) => typeof name === 'string')
			});
			return { done: 'updated' as const };
		});
	},
	delete: async ({ locals, params }) => {
		try {
			await locals.grpc.api(RoleServiceDefinition).deleteRole({ roleId: params.id });
		} catch (e) {
			return refused(e);
		}
		redirect(303, '/admin/roles');
	},
	/** Grant the role to the member named `username`. */
	grant_member: async ({ locals, params, request }) => {
		const data = await request.formData();
		const window = windowOf(data);
		if (window === null) return BAD_WINDOW();
		return attempt(async () => {
			const member = await memberByUsername(locals.grpc, field(data, 'username'));
			if (member === null) return NO_SUCH_MEMBER();
			await locals.grpc
				.api(RoleServiceDefinition)
				.grantOrganizationRole({ roleId: params.id, subject: { memberId: member.id }, window });
			return { done: 'granted' as const };
		});
	},
	/** Grant the role to the group `group_id`, reaching its members and those of the groups under it. */
	grant_group: async ({ locals, params, request }) => {
		const data = await request.formData();
		const groupId = field(data, 'group_id');
		if (groupId === '') return fail(400, { error: 'invalid' } satisfies FormError);
		const window = windowOf(data);
		if (window === null) return BAD_WINDOW();
		return attempt(async () => {
			await locals.grpc.api(RoleServiceDefinition).grantOrganizationRole({ roleId: params.id, groupId, window });
			return { done: 'granted' as const };
		});
	},
	set_window: async ({ locals, params, request }) => {
		const data = await request.formData();
		const window = windowOf(data);
		if (window === null) return BAD_WINDOW();
		return attempt(async () => {
			await locals.grpc
				.api(RoleServiceDefinition)
				.setOrganizationGrantWindow({ roleId: params.id, ...holderOf(data), window });
			return { done: 'window' as const };
		});
	},
	revoke: async ({ locals, params, request }) => {
		const data = await request.formData();
		return attempt(async () => {
			await locals.grpc.api(RoleServiceDefinition).revokeOrganizationRole({ roleId: params.id, ...holderOf(data) });
			return { done: 'revoked' as const };
		});
	}
} satisfies Actions;
