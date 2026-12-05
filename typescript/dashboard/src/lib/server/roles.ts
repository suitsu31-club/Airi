import { Access, RoleKind, Scope, type Permission, type Role } from 'app-protobuf/membership/api/role';

/** A scope as pages and forms name it. */
export type ScopeName = 'organization' | 'group';

export const SCOPES: Record<ScopeName, Scope> = { organization: Scope.ORGANIZATION, group: Scope.GROUP };

export function scopeName(scope: Scope): ScopeName {
	return scope === Scope.GROUP ? 'group' : 'organization';
}

/**
 * Whether `role` grants `permission`: one it lists, or any for `root`, or
 * any read for `secret`, which list none.
 */
export function grants(role: Role, permission: Permission): boolean {
	return (
		role.kind === RoleKind.ROOT ||
		(role.kind === RoleKind.SECRET && permission.access === Access.READ) ||
		role.permissions.includes(permission.name)
	);
}
