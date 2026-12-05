import { fail } from '@sveltejs/kit';
import { ContactVerificationServiceDefinition } from 'app-protobuf/auth/api/contact_verification';
import { Status } from 'grpc-client';
import type { FormError } from '#lib/form-error.js';
import { statusOf } from '#lib/server/sign-in.js';
import type { Actions } from './$types';

/**
 * The link mailed to verify a contact address. Opening it verifies
 * nothing: the member confirms with a POST, so a mail scanner or a
 * prefetch can't.
 */
export const actions = {
	verify: async ({ locals, params }) => {
		try {
			const { contactAddressId } = await locals.grpc
				.api(ContactVerificationServiceDefinition)
				.verifyContactLink({ link: params.token });
			const address = locals.member?.contactAddresses.find((candidate) => candidate.id === contactAddressId);
			return { verified: address?.address ?? null };
		} catch (e) {
			switch (statusOf(e)) {
				case Status.NOT_FOUND:
					return fail(404, { error: 'expired' } satisfies FormError);
				case Status.PERMISSION_DENIED:
					return fail(403, { error: 'other_member' } satisfies FormError);
				default:
					throw e;
			}
		}
	}
} satisfies Actions;
