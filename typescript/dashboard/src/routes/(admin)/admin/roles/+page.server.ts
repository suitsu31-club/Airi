import { redirect } from '@sveltejs/kit';
import { RoleKind, RoleServiceDefinition, type Role } from 'app-protobuf/membership/api/role';
import { refused, required } from '#lib/server/admin.js';
import { grants, SCOPES, scopeName, type ScopeName } from '#lib/server/roles.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

/** The permission matrix of each scope, streamed after the page: its permissions down, its roles across. */
export const load: PageServerLoad = ({ locals }) => {
	const roles = locals.grpc.api(RoleServiceDefinition);
	return {
		matrices: Promise.all([required(roles.listPermissions({})), required(roles.listRoles({}))]).then(
			([{ permissions }, { roles: roleList }]) =>
				(Object.keys(SCOPES) as ScopeName[]).map((scope) => {
					const scoped = permissions.filter((permission) => scopeName(permission.scope) === scope);
					return {
						scope,
						permissions: scoped.map(({ name, description }) => ({ name, description })),
						roles: roleList
							.filter((role) => scopeName(role.scope) === scope)
							.map((role) => ({
								id: role.id,
								name: role.name,
								builtIn: role.kind !== RoleKind.CUSTOM,
								grants: scoped.map((permission) => grants(role, permission))
							}))
					};
				})
		)
	};
};

export const actions = {
	/** Create a custom role without permissions; its page picks them. */
	create: async ({ locals, request }) => {
		const data = await request.formData();
		const scope = SCOPES[field(data, 'scope') as ScopeName] ?? SCOPES.organization;
		let created: Role;
		try {
			created = await locals.grpc.api(RoleServiceDefinition).createRole({
				scope,
				name: field(data, 'name').trim(),
				description: field(data, 'description').trim(),
				permissions: []
			});
		} catch (e) {
			return refused(e);
		}
		redirect(303, `/admin/roles/${created.id}`);
	}
} satisfies Actions;
