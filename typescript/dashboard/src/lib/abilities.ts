/**
 * What the signed-in member may do, from `RoleService/GetEffectivePermissions`
 * (`#lib/server/abilities.ts`). Pages use it to hide what the member may not
 * do; every `api` call checks again, so it is never the check.
 */
export interface Abilities {
	root: boolean;
	/** Holds `secret`: may read everything. */
	secret: boolean;
	/** Organization-scoped permission names. */
	organization: string[];
	/**
	 * Group-scoped permission names by the group they are anchored at; each
	 * covers that group and every group under it.
	 */
	groups: Record<string, string[]>;
}

/**
 * Whether the member holds the organization permission `permission`. A
 * `secret` holder reads everything; read permissions end in `.read`.
 */
export function can(abilities: Abilities, permission: string): boolean {
	return (
		abilities.root ||
		(abilities.secret && permission.endsWith('.read')) ||
		abilities.organization.includes(permission)
	);
}

/**
 * Whether the member holds the group permission `permission` on a group,
 * given as `path`: the IDs of the groups above it and of the group itself.
 */
export function canInGroup(abilities: Abilities, permission: string, path: readonly string[]): boolean {
	return (
		abilities.root ||
		(abilities.secret && permission.endsWith('.read')) ||
		path.some((id) => abilities.groups[id]?.includes(permission) ?? false)
	);
}

/** Whether the member holds the group permission `permission` on some group. */
export function canInSomeGroup(abilities: Abilities, permission: string): boolean {
	return canInGroup(abilities, permission, Object.keys(abilities.groups));
}

/** The pages of the admin console, in the sidebar's order. */
export const ADMIN_SECTIONS = [
	// Connection
	'applications',
	'access',
	'service-accounts',
	'upstream',
	'webhooks',
	'signing-keys',
	// Organization
	'members',
	'groups',
	'roles',
	'invitations',
	'join-requests',
	// Administration
	'site',
	'mail',
	'sign-in',
	'audit'
] as const;

export type AdminSection = (typeof ADMIN_SECTIONS)[number];

/** Whether the member may open an admin page at all. */
export function canOpen(abilities: Abilities, section: AdminSection): boolean {
	switch (section) {
		case 'members':
		case 'invitations':
			return can(abilities, 'membership.members.read');
		case 'groups':
			return can(abilities, 'membership.groups.read') || canInSomeGroup(abilities, 'membership.group.read');
		case 'roles':
			return can(abilities, 'membership.roles.read');
		case 'join-requests':
			return (
				can(abilities, 'membership.groups.write') || canInSomeGroup(abilities, 'membership.group.members.write')
			);
		case 'access':
			return can(abilities, 'membership.access_rules.read') && can(abilities, 'connection.applications.read');
		case 'applications':
			return can(abilities, 'connection.applications.read');
		case 'upstream':
			return can(abilities, 'auth.upstream_providers.read');
		case 'sign-in':
			return can(abilities, 'auth.settings.read');
		case 'site':
			return can(abilities, 'membership.site.read');
		case 'mail':
			return can(abilities, 'notification.mail.read');
		case 'webhooks':
			return can(abilities, 'connection.webhooks.read');
		case 'signing-keys':
			return can(abilities, 'connection.signing_keys.read');
		case 'service-accounts':
			return can(abilities, 'membership.service_accounts.read');
		case 'audit':
			return can(abilities, 'auth.audit_log.read');
	}
}
