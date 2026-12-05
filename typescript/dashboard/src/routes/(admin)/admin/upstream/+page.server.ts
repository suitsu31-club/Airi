import { fail, type ActionFailure } from '@sveltejs/kit';
import { SignInSettingsServiceDefinition } from 'app-protobuf/auth/api/sign_in_settings';
import {
	UpstreamProviderKind,
	UpstreamProviderServiceDefinition
} from 'app-protobuf/auth/api/upstream_provider';
import { ClientError, Status } from 'grpc-client';
import type { FormError } from '#lib/form-error.js';
import { allowed, optional, refused, required } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

type KindName = 'oidc' | 'google' | 'github' | 'discord';

const KINDS: Record<KindName, UpstreamProviderKind> = {
	oidc: UpstreamProviderKind.OIDC,
	google: UpstreamProviderKind.GOOGLE,
	github: UpstreamProviderKind.GITHUB,
	discord: UpstreamProviderKind.DISCORD
};

function kindName(kind: UpstreamProviderKind): KindName | null {
	const found = Object.entries(KINDS).find(([, value]) => value === kind);
	return found === undefined ? null : (found[0] as KindName);
}

/** The failure of a provider form app-server refused: INVALID_ARGUMENT is a bad value. */
function refusedForm(e: unknown): ActionFailure<FormError> {
	if (e instanceof ClientError && e.code === Status.INVALID_ARGUMENT) return fail(400, { error: 'invalid' });
	return refused(e);
}

/**
 * The upstream providers, streaming in after the page, and the redirect URI
 * to register with each; that needs `auth.settings.read`: `null` without it.
 */
export const load: PageServerLoad = async ({ locals }) => {
	// Awaited first: a failure here must not leave the streamed list's rejection unhandled.
	const settings = await allowed(locals.grpc.api(SignInSettingsServiceDefinition).getSignInSettings({}));
	return {
		providers: required(locals.grpc.api(UpstreamProviderServiceDefinition).listUpstreamProviders({})).then(
			({ providers }) =>
				providers.map((provider) => ({
					id: provider.id,
					kind: kindName(provider.kind),
					displayName: provider.displayName,
					issuer: provider.issuer ?? null,
					clientId: provider.clientId,
					linkByVerifiedEmail: provider.linkByVerifiedEmail,
					enabled: provider.enabled,
					createdAt: provider.createdAt ?? null
				}))
		),
		redirectUri: settings?.upstreamRedirectUri ?? null
	};
};

export const actions = {
	/** Add a provider; the issuer is OIDC's only. */
	create: async ({ locals, request }) => {
		const data = await request.formData();
		const name = field(data, 'kind');
		if (!(name in KINDS)) return fail(400, { error: 'invalid' } satisfies FormError);
		const kind = KINDS[name as KindName];
		try {
			await locals.grpc.api(UpstreamProviderServiceDefinition).createUpstreamProvider({
				kind,
				displayName: field(data, 'display_name').trim(),
				issuer: kind === UpstreamProviderKind.OIDC ? optional(data, 'issuer') : undefined,
				clientId: field(data, 'client_id').trim(),
				clientSecret: field(data, 'client_secret'),
				linkByVerifiedEmail: data.has('link_by_verified_email'),
				enabled: data.has('enabled')
			});
			return { done: 'created' as const };
		} catch (e) {
			return refusedForm(e);
		}
	},
	/** Change a provider; an empty client secret keeps the current one. */
	update: async ({ locals, request }) => {
		const data = await request.formData();
		const secret = field(data, 'client_secret');
		try {
			await locals.grpc.api(UpstreamProviderServiceDefinition).updateUpstreamProvider({
				id: field(data, 'id'),
				displayName: field(data, 'display_name').trim(),
				clientId: field(data, 'client_id').trim(),
				clientSecret: secret === '' ? undefined : secret,
				linkByVerifiedEmail: data.has('link_by_verified_email'),
				enabled: data.has('enabled')
			});
			return { done: 'updated' as const };
		} catch (e) {
			return refusedForm(e);
		}
	},
	/** Delete a provider; FAILED_PRECONDITION while an account is linked through it. */
	delete: async ({ locals, request }) => {
		const data = await request.formData();
		try {
			await locals.grpc.api(UpstreamProviderServiceDefinition).deleteUpstreamProvider({ id: field(data, 'id') });
			return { done: 'deleted' as const };
		} catch (e) {
			if (e instanceof ClientError && e.code === Status.FAILED_PRECONDITION) {
				return fail(409, { error: 'provider_in_use' } satisfies FormError);
			}
			return refused(e);
		}
	}
} satisfies Actions;
