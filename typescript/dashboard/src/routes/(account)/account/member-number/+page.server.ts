import { error } from '@sveltejs/kit';
import { MemberNumberServiceDefinition } from 'app-protobuf/example/api/member_number';
import { required } from '#lib/server/admin.js';
import type { PageServerLoad } from './$types';

/**
 * The member's number from the example module (docs/add-a-module.md); it
 * streams in after the page. `null` while the member has none.
 */
export const load: PageServerLoad = ({ locals }) => {
	if (locals.member === null) error(401, 'Not signed in');
	const numbers = locals.grpc.api(MemberNumberServiceDefinition);
	return {
		memberNumber: required(numbers.getMemberNumber({})).then(({ memberNumber }) =>
			memberNumber === undefined
				? null
				: { number: memberNumber.number.toString(), issuedAt: memberNumber.issuedAt ?? null }
		)
	};
};
