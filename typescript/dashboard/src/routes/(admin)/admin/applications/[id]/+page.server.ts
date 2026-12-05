import { fail, redirect } from '@sveltejs/kit';
import { ApplicationServiceDefinition, ClientType } from 'app-protobuf/connection/api/application';
import { applicationForm, formValues, refusedForm, sampleConfig } from '#lib/applications.js';
import type { FormError } from '#lib/form-error.js';
import { attempt, refused, required } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

/** How long the old secret keeps working after a rotation, in seconds: at once, an hour, a day, a week. */
const OVERLAPS = [0, 3600, 86400, 604800];

/** An application, its client's unexpired secrets, and the settings of its relying party (without the secret). */
export const load: PageServerLoad = async ({ locals, params }) => {
	const applications = locals.grpc.api(ApplicationServiceDefinition);
	const [application, provider] = await Promise.all([
		required(applications.getApplication({ id: params.id })),
		required(applications.getProviderInfo({}))
	]);
	const oidc = application.oidc;
	const clientId = oidc?.clientId ?? application.id;
	return {
		application: {
			id: application.id,
			name: application.name,
			clientId,
			confidential: oidc?.clientType !== ClientType.PUBLIC,
			values: formValues(application),
			secrets: (oidc?.secrets ?? []).map(({ id, createdAt, expiresAt }) => ({
				id,
				createdAt: createdAt ?? null,
				expiresAt: expiresAt ?? null
			})),
			createdAt: application.createdAt ?? null,
			updatedAt: application.updatedAt ?? null
		},
		discoveryUrl: provider.discoveryUrl,
		sample: sampleConfig({
			issuer: provider.issuer,
			discoveryUrl: provider.discoveryUrl,
			clientId,
			clientSecret: null,
			redirectUri: oidc?.redirectUris[0] ?? '',
			scopes: oidc?.allowedScopes ?? []
		})
	};
};

export const actions = {
	/** Replace every setting; the client type never changes. */
	update: async ({ locals, params, request }) => {
		const form = applicationForm(await request.formData());
		if (form === null) return fail(400, { error: 'invalid' } satisfies FormError);
		try {
			await locals.grpc.api(ApplicationServiceDefinition).updateApplication({
				id: params.id,
				name: form.name,
				iconUrl: form.iconUrl,
				launchUrl: form.launchUrl,
				oidc: form.oidc
			});
			return { done: 'saved' as const };
		} catch (e) {
			return refusedForm(e);
		}
	},
	/** Issue a new client secret, in this response only; the newest old one expires after `overlap_secs`. */
	rotate: async ({ locals, params, request }) => {
		const overlapSecs = Number(field(await request.formData(), 'overlap_secs'));
		if (!OVERLAPS.includes(overlapSecs)) return fail(400, { error: 'invalid' } satisfies FormError);
		return attempt(async () => {
			const { secret, clientSecret } = await locals.grpc
				.api(ApplicationServiceDefinition)
				.rotateClientSecret({ applicationId: params.id, overlapSecs });
			return { rotated: { value: clientSecret, expiresAt: secret?.expiresAt ?? null } };
		});
	},
	delete: async ({ locals, params }) => {
		try {
			await locals.grpc.api(ApplicationServiceDefinition).deleteApplication({ id: params.id });
		} catch (e) {
			return refused(e);
		}
		redirect(303, '/admin/applications');
	}
} satisfies Actions;
