import { GroupServiceDefinition } from 'app-protobuf/membership/api/group';
import { allowed, required } from '#lib/server/admin.js';
import type { LayoutServerLoad } from './$types';

/**
 * A group and the groups above it. A maintainer may read only from the group
 * their role is anchored at down, so the walk up stops at the first group
 * they may not read.
 */
export const load: LayoutServerLoad = async ({ locals, params }) => {
	const groups = locals.grpc.api(GroupServiceDefinition);
	const group = await required(groups.getGroup({ groupId: params.id }));
	const ancestors: { id: string; name: string }[] = [];
	for (let parentId = group.parentId; parentId !== undefined; ) {
		const parent = await allowed(groups.getGroup({ groupId: parentId }));
		if (parent === null) break;
		ancestors.unshift({ id: parent.id, name: parent.name });
		parentId = parent.parentId;
	}
	return {
		group: {
			id: group.id,
			name: group.name,
			slug: group.slug,
			description: group.description,
			parentId: group.parentId ?? null,
			acceptsJoinRequests: group.acceptsJoinRequests
		},
		ancestors,
		/** The IDs of the groups above it that the member may read, and its own. */
		path: [...ancestors.map(({ id }) => id), group.id]
	};
};
