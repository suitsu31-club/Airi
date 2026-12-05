import { GroupServiceDefinition, type GroupCandidate } from 'app-protobuf/membership/api/group';
import { Status } from 'grpc-client';
import { statusOf } from '#lib/server/sign-in.js';

/**
 * The active member named `username`, as one who may add members to the
 * group or grant roles in it may look it up; `null` for no such member.
 */
export async function candidate(locals: App.Locals, groupId: string, username: string): Promise<GroupCandidate | null> {
	try {
		return await locals.grpc.api(GroupServiceDefinition).findGroupCandidate({ groupId, username });
	} catch (e) {
		if (statusOf(e) === Status.NOT_FOUND) return null;
		throw e;
	}
}
