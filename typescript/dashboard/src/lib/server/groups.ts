import { GroupServiceDefinition, type Group } from 'app-protobuf/membership/api/group';
import { RoleServiceDefinition } from 'app-protobuf/membership/api/role';
import { ClientError, Status } from 'grpc-client';
import type { TreeGroup, TreePage } from '#lib/admin.js';
import { allowed, PAGE_SIZE, required } from '#lib/server/admin.js';

function treeGroup({ id, name, slug }: Group): TreeGroup {
	return { id, name, slug };
}

/**
 * A page of the groups under `parentId`. Without a parent, the top of the
 * tree the member may read: the top-level groups with
 * `membership.groups.read`, else the groups their `membership.group.read`
 * is anchored at.
 */
export async function treePage(locals: App.Locals, parentId: string | null, pageToken: string): Promise<TreePage> {
	const groups = locals.grpc.api(GroupServiceDefinition);
	const page = { pageSize: PAGE_SIZE, pageToken };
	if (parentId !== null) {
		const children = await required(groups.listGroups({ parentId, page }));
		return { groups: children.groups.map(treeGroup), next: children.nextPageToken || null };
	}
	try {
		const top = await groups.listGroups({ page });
		return { groups: top.groups.map(treeGroup), next: top.nextPageToken || null };
	} catch (e) {
		if (!(e instanceof ClientError && e.code === Status.PERMISSION_DENIED) || locals.member === null) throw e;
	}
	const effective = await required(
		locals.grpc.api(RoleServiceDefinition).getEffectivePermissions({ subject: { memberId: locals.member.id } })
	);
	const anchors = effective.groupPermissions
		.filter(({ permissions }) => permissions.includes('membership.group.read'))
		.map(({ groupId }) => groupId);
	const found = await Promise.all(anchors.map((groupId) => allowed(groups.getGroup({ groupId }))));
	return { groups: found.flatMap((group) => (group === null ? [] : [treeGroup(group)])), next: null };
}
