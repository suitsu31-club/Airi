import { error, fail } from '@sveltejs/kit';
import { ContactVerificationServiceDefinition } from 'app-protobuf/auth/api/contact_verification';
import { MemberServiceDefinition } from 'app-protobuf/membership/api/member';
import { ClientError, RetryAfter, Status } from 'grpc-client';
import type { FormError } from '#lib/form-error.js';
import { optional, refused } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import { guarded } from '#lib/server/step-up.js';
import type { Actions, PageServerLoad } from './$types';

/** The signed-in member's ID. */
function self(locals: App.Locals): string {
	if (locals.member === null) error(401, 'Not signed in');
	return locals.member.id;
}

/** The member's profile and contact addresses. */
export const load: PageServerLoad = async ({ locals }) => {
	self(locals);
	const member = await locals.grpc.api(MemberServiceDefinition).getSelf({});
	return {
		profile: {
			username: member.username ?? '',
			displayName: member.displayName ?? '',
			locale: member.locale ?? ''
		},
		addresses: member.contactAddresses.map(({ id, address, verified, isPrimary, isNotification }) => ({
			id,
			address,
			verified,
			isPrimary,
			isNotification
		}))
	};
};

/** A wrong code is the member's typo, not a conflict. */
function wrongCode(e: unknown) {
	if (e instanceof ClientError && e.code === Status.INVALID_ARGUMENT) {
		return fail(400, { error: 'invalid' } satisfies FormError);
	}
	return refused(e);
}

export const actions = {
	profile: async (event) => {
		const memberId = self(event.locals);
		const data = await event.request.formData();
		return guarded(event, async () => {
			await event.locals.grpc.api(MemberServiceDefinition).updateMemberProfile({
				memberId,
				displayName: optional(data, 'display_name'),
				// Empty resets it to the site default.
				locale: field(data, 'locale').trim()
			});
			return { done: 'profile' as const };
		});
	},
	username: async (event) => {
		const memberId = self(event.locals);
		const username = field(await event.request.formData(), 'username').trim();
		return guarded(event, async () => {
			await event.locals.grpc.api(MemberServiceDefinition).changeMemberUsername({ memberId, username });
			return { done: 'username' as const };
		});
	},
	add_address: async (event) => {
		const memberId = self(event.locals);
		const address = field(await event.request.formData(), 'address').trim();
		return guarded(event, async () => {
			await event.locals.grpc
				.api(MemberServiceDefinition)
				.addContactAddress({ memberId, address, verified: false });
			return { done: 'address_added' as const };
		});
	},
	remove_address: async (event) => {
		const memberId = self(event.locals);
		const contactAddressId = field(await event.request.formData(), 'address_id');
		return guarded(event, async () => {
			await event.locals.grpc.api(MemberServiceDefinition).removeContactAddress({ memberId, contactAddressId });
			return { done: 'address_removed' as const };
		});
	},
	set_primary: async (event) => {
		const memberId = self(event.locals);
		const contactAddressId = field(await event.request.formData(), 'address_id');
		return guarded(event, async () => {
			await event.locals.grpc
				.api(MemberServiceDefinition)
				.setPrimaryContactAddress({ memberId, contactAddressId });
			return { done: 'primary' as const };
		});
	},
	set_notification: async (event) => {
		const memberId = self(event.locals);
		// Empty clears the choice: notices go to every verified address.
		const contactAddressId = field(await event.request.formData(), 'address_id');
		return guarded(event, async () => {
			await event.locals.grpc
				.api(MemberServiceDefinition)
				.setNotificationContactAddress({ memberId, contactAddressId });
			return { done: 'notification' as const };
		});
	},
	request_verification: async (event) => {
		self(event.locals);
		const contactAddressId = field(await event.request.formData(), 'address_id');
		const wait = new RetryAfter();
		try {
			const { expiresAt } = await event.locals.grpc
				.api(ContactVerificationServiceDefinition)
				.requestContactVerification({ contactAddressId }, wait.options);
			return { requested: contactAddressId, expiresAt: expiresAt ?? null };
		} catch (e) {
			if (e instanceof ClientError && e.code === Status.RESOURCE_EXHAUSTED) {
				return fail(429, { error: 'rate_limited', retryAfter: wait.seconds } satisfies FormError);
			}
			return refused(e);
		}
	},
	verify_code: async (event) => {
		self(event.locals);
		const data = await event.request.formData();
		const contactAddressId = field(data, 'address_id');
		const code = field(data, 'code').trim();
		return guarded(
			event,
			async () => {
				await event.locals.grpc
					.api(ContactVerificationServiceDefinition)
					.verifyContactAddress({ contactAddressId, code });
				return { done: 'verified' as const };
			},
			wrongCode
		);
	}
} satisfies Actions;
