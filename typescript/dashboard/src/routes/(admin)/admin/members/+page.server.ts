import { MemberServiceDefinition } from 'app-protobuf/membership/api/member';
import { memberLabel, memberStateName, memberStateOf, pageOf, required } from '#lib/server/admin.js';
import type { PageServerLoad } from './$types';

/**
 * Members matching `q` (a username prefix or part of a display name), in the
 * state `state`; the list streams in after the page.
 */
export const load: PageServerLoad = ({ locals, url }) => {
	const query = url.searchParams.get('q') ?? '';
	const state = memberStateOf(url.searchParams.get('state'));
	return {
		query,
		state: state === undefined ? '' : memberStateName(state),
		listing: required(
			locals.grpc.api(MemberServiceDefinition).listMembers({ query, state, page: pageOf(url) })
		).then((listed) => ({
			members: listed.members.map((member) => ({
				id: member.id,
				name: memberLabel(member),
				username: member.username ?? null,
				state: memberStateName(member.state),
				createdAt: member.createdAt ?? null
			})),
			nextPage: listed.nextPageToken || null
		}))
	};
};
