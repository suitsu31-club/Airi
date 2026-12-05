import { error, type Cookies } from '@sveltejs/kit';
import { RoleServiceDefinition } from 'app-protobuf/membership/api/role';
import type { Abilities } from '#lib/abilities.js';
import { SIDEBAR_COOKIE_NAME } from '#lib/components/ui/sidebar/constants.js';
import { memberName } from '#lib/server/session.js';

/**
 * What the frame of a members-only page shows: who is signed in, what they
 * may do (which decides the sidebar's links), and whether the sidebar is
 * open, which the sidebar keeps in a cookie.
 */
export async function shell({ locals, cookies }: { locals: App.Locals; cookies: Cookies }) {
	const name = memberName(locals);
	return {
		memberName: name,
		abilities: await abilitiesOf(locals),
		sidebarOpen: cookies.get(SIDEBAR_COOKIE_NAME) !== 'false'
	};
}

async function abilitiesOf(locals: App.Locals): Promise<Abilities> {
	if (locals.member === null) error(401, 'Not signed in');
	const effective = await locals.grpc
		.api(RoleServiceDefinition)
		.getEffectivePermissions({ subject: { memberId: locals.member.id } });
	return {
		root: effective.root,
		secret: effective.secret,
		organization: effective.organizationPermissions,
		groups: Object.fromEntries(effective.groupPermissions.map(({ groupId, permissions }) => [groupId, permissions]))
	};
}
