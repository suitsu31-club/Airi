import { error } from '@sveltejs/kit';
import { getRequestEvent, query } from '$app/server';
import type { TreePage } from '#lib/admin.js';
import { treePage } from '#lib/server/groups.js';

/**
 * A page of the groups under `parentId`, or of the top of the tree the
 * member may read when it is `null`: what a tree of groups loads as it
 * opens. GroupService checks every call.
 */
export const groupChildren = query(
	'unchecked',
	async (arg: { parentId: string | null; pageToken: string }): Promise<TreePage> => {
		const { parentId, pageToken } = arg ?? {};
		if ((parentId !== null && typeof parentId !== 'string') || typeof pageToken !== 'string') {
			error(400, 'Bad request');
		}
		return treePage(getRequestEvent().locals, parentId, pageToken);
	}
);
