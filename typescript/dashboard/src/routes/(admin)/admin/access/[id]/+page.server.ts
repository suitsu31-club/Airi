import { ApplicationServiceDefinition } from 'app-protobuf/connection/api/application';
import { AccessRuleServiceDefinition } from 'app-protobuf/membership/api/access_rule';
import { RoleServiceDefinition } from 'app-protobuf/membership/api/role';
import { allowed, attempt, groupNames, required, subjectViews } from '#lib/server/admin.js';
import { scopeName } from '#lib/server/roles.js';
import type { Actions, PageServerLoad } from './$types';

/** The resource kind of an application (`connection::services::APPLICATION_RESOURCE_KIND`). */
const APPLICATION = 'connection.application';

/**
 * An application and who may use it. The roles to choose from need
 * `membership.roles.read`: `null` without it.
 */
export const load: PageServerLoad = async ({ locals, params }) => {
	const resource = { kind: APPLICATION, id: params.id };
	const [application, rule, roleList] = await Promise.all([
		required(locals.grpc.api(ApplicationServiceDefinition).getApplication({ id: params.id })),
		required(locals.grpc.api(AccessRuleServiceDefinition).getAccessRule({ resource })),
		allowed(locals.grpc.api(RoleServiceDefinition).listRoles({}))
	]);
	const [groups, [owner]] = await Promise.all([
		groupNames(locals.grpc, rule.groupIds),
		subjectViews(locals.grpc, [rule.owner])
	]);
	return {
		application: { id: application.id, name: application.name },
		rule: {
			owner,
			everyone: rule.everyone,
			groups: rule.groupIds.map((id) => ({ id, name: groups.get(id) ?? id })),
			roleIds: rule.roleIds,
			updatedAt: rule.updatedAt ?? null
		},
		roles: roleList?.roles.map(({ id, name, scope }) => ({ id, name, scope: scopeName(scope) })) ?? null
	};
};

export const actions = {
	/** Replace whom the rule admits besides the owner. */
	set: async ({ locals, params, request }) => {
		const data = await request.formData();
		const ids = (name: string) => data.getAll(name).filter((id) => typeof id === 'string');
		return attempt(async () => {
			await locals.grpc.api(AccessRuleServiceDefinition).setAccessRule({
				resource: { kind: APPLICATION, id: params.id },
				everyone: data.has('everyone'),
				groupIds: ids('group_ids'),
				roleIds: ids('role_ids')
			});
			return { done: 'saved' as const };
		});
	}
} satisfies Actions;
