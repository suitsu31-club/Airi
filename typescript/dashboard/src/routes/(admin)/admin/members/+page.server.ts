import { MemberServiceDefinition } from 'app-protobuf/membership/api/member';
import { memberLabel, memberStateName, memberStateOf, pageOf, required } from '#lib/server/admin.js';
import type { PageServerLoad } from './$types';

/** Members matching `q` (a username prefix or part of a display name), in the state `state`. */
export const load: PageServerLoad = async ({ locals, url }) => {
	const query = url.searchParams.get('q') ?? '';
	const state = memberStateOf(url.searchParams.get('state'));
	const listed = await required(
		locals.grpc.api(MemberServiceDefinition).listMembers({ query, state, page: pageOf(url) })
	);
	return {
		query,
		state: state === undefined ? '' : memberStateName(state),
		members: listed.members.map((member) => ({
			id: member.id,
			name: memberLabel(member),
			username: member.username ?? null,
			state: memberStateName(member.state),
			createdAt: member.createdAt ?? null
		})),
		nextPage: listed.nextPageToken || null
	};
};
