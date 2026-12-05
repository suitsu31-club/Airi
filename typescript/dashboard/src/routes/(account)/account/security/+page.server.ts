import { error, fail, redirect } from '@sveltejs/kit';
import { PasskeyServiceDefinition } from 'app-protobuf/auth/api/passkey';
import { PasswordServiceDefinition } from 'app-protobuf/auth/api/password';
import { TotpServiceDefinition } from 'app-protobuf/auth/api/totp';
import { UpstreamIdentityServiceDefinition } from 'app-protobuf/auth/api/upstream_identity';
import { UpstreamSignInServiceDefinition } from 'app-protobuf/auth/edge/upstream';
import { ClientError, Status } from 'grpc-client';
import { renderSVG } from 'uqr';
import type { FormError } from '#lib/form-error.js';
import { attempt, lastMethod, refused, required } from '#lib/server/admin.js';
import { field, setUpstreamBinding, signInProviders } from '#lib/server/sign-in.js';
import { guarded } from '#lib/server/step-up.js';
import { deviceOf } from '#lib/user-agent.js';
import type { Actions, PageServerLoad } from './$types';

/** Where an upstream provider sends the browser back after linking, with `?upstream=<outcome>`. */
const SECURITY_PAGE = '/account/security';

/** How a link to an upstream account ended, as `proto/auth/edge/upstream.proto` names it. */
const OUTCOMES = ['accepted', 'rejected', 'taken', 'cancelled', 'failed'] as const;

/**
 * The member's ways to sign in: passkeys, password, second factors and
 * linked accounts; the passkeys and linked accounts stream in after the page.
 */
export const load: PageServerLoad = async (event) => {
	const { locals, url } = event;
	if (locals.member === null) error(401, 'Not signed in');
	// Awaited first, so a failure here leaves no stream below unhandled.
	const [password, factors, providers] = await Promise.all([
		locals.grpc.api(PasswordServiceDefinition).getPassword({}),
		locals.grpc.api(TotpServiceDefinition).getSecondFactors({}),
		signInProviders(event)
	]);
	const passkeys = required(locals.grpc.api(PasskeyServiceDefinition).listPasskeys({})).then(({ passkeys }) =>
		passkeys.map(({ id, name, createdAt, lastUsedAt, backedUp }) => ({
			id,
			name,
			createdAt: createdAt ?? null,
			lastUsedAt: lastUsedAt ?? null,
			synced: backedUp
		}))
	);
	const identities = required(locals.grpc.api(UpstreamIdentityServiceDefinition).listUpstreamIdentities({})).then(
		({ identities }) =>
			identities.map(({ id, providerId, providerDisplayName, label, createdAt, lastUsedAt }) => ({
				id,
				providerId,
				providerName: providerDisplayName,
				label: label ?? null,
				createdAt: createdAt ?? null,
				lastUsedAt: lastUsedAt ?? null
			}))
	);
	return {
		passkeys,
		passwordChangedAt: password.changedAt ?? null,
		totp: factors.totpEnrolledAt
			? { enrolledAt: factors.totpEnrolledAt, lastUsedAt: factors.totpLastUsedAt ?? null }
			: null,
		recoveryCodesLeft: factors.recoveryCodesLeft,
		identities,
		providers,
		upstreamMessage: OUTCOMES.find((outcome) => outcome === url.searchParams.get('upstream')) ?? null
	};
};

/** A value app-server didn't accept, with its rule (the password's length) when it gave one. */
function invalid(e: unknown) {
	if (e instanceof ClientError && e.code === Status.INVALID_ARGUMENT) {
		return fail(400, { error: 'invalid', detail: e.details || undefined } satisfies FormError);
	}
	return refused(e);
}

/** A wrong code is the member's typo, not a conflict. */
function wrongCode(e: unknown) {
	if (e instanceof ClientError && e.code === Status.INVALID_ARGUMENT) {
		return fail(400, { error: 'invalid' } satisfies FormError);
	}
	return refused(e);
}

export const actions = {
	passkeyOptions: (event) =>
		guarded(event, async () => {
			const { options } = await event.locals.grpc.api(PasskeyServiceDefinition).startPasskeyRegistration({});
			return { options };
		}),
	passkey: async (event) => {
		const credential = field(await event.request.formData(), 'credential');
		if (credential === '') return fail(400, { error: 'passkey_failed' } satisfies FormError);
		const name = deviceOf(event.request.headers.get('user-agent') ?? undefined);
		return guarded(event, async () => {
			await event.locals.grpc.api(PasskeyServiceDefinition).finishPasskeyRegistration({ name, credential });
			return { done: 'passkey_added' as const };
		});
	},
	rename_passkey: async ({ locals, request }) => {
		const data = await request.formData();
		const passkeyId = field(data, 'passkey_id');
		const name = field(data, 'name').trim();
		return attempt(async () => {
			await locals.grpc.api(PasskeyServiceDefinition).renamePasskey({ passkeyId, name });
			return { done: 'passkey_renamed' as const };
		});
	},
	delete_passkey: async (event) => {
		const passkeyId = field(await event.request.formData(), 'passkey_id');
		return guarded(
			event,
			async () => {
				await event.locals.grpc.api(PasskeyServiceDefinition).deletePasskey({ passkeyId });
				return { done: 'passkey_removed' as const };
			},
			lastMethod
		);
	},
	set_password: async (event) => {
		const data = await event.request.formData();
		const password = field(data, 'password');
		if (password !== field(data, 'confirm')) {
			return fail(400, { error: 'passwords_differ' } satisfies FormError);
		}
		return guarded(
			event,
			async () => {
				const { sessionsEnded } = await event.locals.grpc
					.api(PasswordServiceDefinition)
					.setPassword({ password });
				return { done: 'password_set' as const, sessionsEnded };
			},
			invalid
		);
	},
	totp_start: (event) =>
		guarded(event, async () => {
			const { uri, secret } = await event.locals.grpc.api(TotpServiceDefinition).startTotpEnrolment({});
			// Inline SVG: the CSP blocks `data:` images.
			return { totp: { uri, secret, qr: renderSVG(uri) } };
		}),
	totp_confirm: async (event) => {
		const code = field(await event.request.formData(), 'code').replace(/\s/g, '');
		return guarded(
			event,
			async () => {
				const { recoveryCodes } = await event.locals.grpc
					.api(TotpServiceDefinition)
					.confirmTotpEnrolment({ code });
				return { recoveryCodes };
			},
			wrongCode
		);
	},
	totp_delete: (event) =>
		guarded(event, async () => {
			await event.locals.grpc.api(TotpServiceDefinition).deleteTotp({});
			return { done: 'totp_removed' as const };
		}),
	recovery_regenerate: (event) =>
		guarded(event, async () => {
			const { recoveryCodes } = await event.locals.grpc.api(TotpServiceDefinition).regenerateRecoveryCodes({});
			return { recoveryCodes };
		}),
	link_upstream: async (event) => {
		const providerId = field(await event.request.formData(), 'provider');
		if (providerId === '') return fail(400, { error: 'invalid' } satisfies FormError);
		const authorization = await guarded(event, () =>
			event.locals.grpc
				.edge(UpstreamSignInServiceDefinition)
				.beginUpstreamLink({ providerId, returnTo: SECURITY_PAGE })
		);
		if (!('binding' in authorization)) return authorization;
		setUpstreamBinding(event.cookies, authorization.binding);
		// The provider's authorization endpoint, as app-server built it.
		redirect(303, authorization.url, { external: true });
	},
	unlink_upstream: async (event) => {
		const identityId = field(await event.request.formData(), 'identity_id');
		return guarded(
			event,
			async () => {
				await event.locals.grpc.api(UpstreamIdentityServiceDefinition).unlinkUpstreamIdentity({ identityId });
				return { done: 'upstream_unlinked' as const };
			},
			lastMethod
		);
	}
} satisfies Actions;
