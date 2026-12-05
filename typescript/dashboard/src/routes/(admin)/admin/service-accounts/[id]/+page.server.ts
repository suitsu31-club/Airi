import { fail } from '@sveltejs/kit';
import { ServiceAccountSecretServiceDefinition, type IssuedServiceAccountSecret } from 'app-protobuf/auth/api/service_account_secret';
import { ServiceAccountServiceDefinition } from 'app-protobuf/membership/api/service_account';
import type { FormError } from '#lib/form-error.js';
import { allowed, attempt, BAD_WINDOW, dateOf, required } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import { accountStateName } from '../state.js';
import type { Actions, PageServerLoad } from './$types';

/** The overlaps a rotation offers, in seconds: none, an hour, a day. */
const OVERLAPS = [0, 3600, 86400];

/** A service account and, when the caller may read them, its secrets (`null` otherwise), which stream in after the page. */
export const load: PageServerLoad = async ({ locals, params }) => {
	const serviceAccountId = params.id;
	// Awaited first: a failure here must not leave the streamed secrets' rejection unhandled.
	const account = await required(locals.grpc.api(ServiceAccountServiceDefinition).getServiceAccount({ serviceAccountId }));
	return {
		account: {
			id: account.id,
			name: account.displayName || account.username,
			username: account.username,
			displayName: account.displayName,
			state: accountStateName(account.state),
			createdAt: account.createdAt ?? null,
			deletedAt: account.deletedAt ?? null
		},
		secrets: allowed(
			locals.grpc.api(ServiceAccountSecretServiceDefinition).listServiceAccountSecrets({ serviceAccountId })
		).then(
			(listed) =>
				listed?.secrets.map(({ id, name, createdAt, expiresAt, lastUsedAt }) => ({
					id,
					name,
					createdAt: createdAt ?? null,
					expiresAt: expiresAt ?? null,
					lastUsedAt: lastUsedAt ?? null
				})) ?? null
		)
	};
};

/** A new secret as the page shows it, once. */
function issued({ secret, value }: IssuedServiceAccountSecret) {
	return { issued: { name: secret?.name ?? '', value } };
}

export const actions = {
	rename: async ({ locals, params, request }) => {
		const displayName = field(await request.formData(), 'display_name').trim();
		return attempt(async () => {
			await locals.grpc
				.api(ServiceAccountServiceDefinition)
				.updateServiceAccount({ serviceAccountId: params.id, displayName });
			return { done: 'renamed' as const };
		});
	},
	username: async ({ locals, params, request }) => {
		const username = field(await request.formData(), 'username').trim();
		return attempt(async () => {
			await locals.grpc
				.api(ServiceAccountServiceDefinition)
				.changeServiceAccountUsername({ serviceAccountId: params.id, username });
			return { done: 'username' as const };
		});
	},
	suspend: ({ locals, params }) =>
		attempt(async () => {
			await locals.grpc.api(ServiceAccountServiceDefinition).suspendServiceAccount({ serviceAccountId: params.id });
			return { done: 'suspended' as const };
		}),
	reinstate: ({ locals, params }) =>
		attempt(async () => {
			await locals.grpc
				.api(ServiceAccountServiceDefinition)
				.reinstateServiceAccount({ serviceAccountId: params.id });
			return { done: 'reinstated' as const };
		}),
	delete: ({ locals, params }) =>
		attempt(async () => {
			await locals.grpc.api(ServiceAccountServiceDefinition).deleteServiceAccount({ serviceAccountId: params.id });
			return { done: 'deleted' as const };
		}),
	restore: ({ locals, params }) =>
		attempt(async () => {
			await locals.grpc.api(ServiceAccountServiceDefinition).restoreServiceAccount({ serviceAccountId: params.id });
			return { done: 'restored' as const };
		}),
	/** A new secret named `name`, expiring at `expires_at` (UTC; empty never expires). */
	create_secret: async ({ locals, params, request }) => {
		const data = await request.formData();
		const expiresAt = dateOf(data, 'expires_at');
		if (expiresAt === null) return BAD_WINDOW();
		return attempt(async () =>
			issued(
				await locals.grpc.api(ServiceAccountSecretServiceDefinition).createServiceAccountSecret({
					serviceAccountId: params.id,
					name: field(data, 'name').trim(),
					expiresAt
				})
			)
		);
	},
	/** Replace `secret_id` with a new secret; the old one keeps working for `overlap` seconds. */
	rotate_secret: async ({ locals, params, request }) => {
		const data = await request.formData();
		const expiresAt = dateOf(data, 'expires_at');
		if (expiresAt === null) return BAD_WINDOW();
		const overlapSeconds = Number(field(data, 'overlap'));
		if (!OVERLAPS.includes(overlapSeconds)) return fail(400, { error: 'invalid' } satisfies FormError);
		return attempt(async () =>
			issued(
				await locals.grpc.api(ServiceAccountSecretServiceDefinition).rotateServiceAccountSecret({
					serviceAccountId: params.id,
					secretId: field(data, 'secret_id'),
					overlapSeconds,
					expiresAt
				})
			)
		);
	},
	revoke_secret: async ({ locals, params, request }) => {
		const secretId = field(await request.formData(), 'secret_id');
		return attempt(async () => {
			await locals.grpc
				.api(ServiceAccountSecretServiceDefinition)
				.revokeServiceAccountSecret({ serviceAccountId: params.id, secretId });
			return { done: 'revoked' as const };
		});
	}
} satisfies Actions;
