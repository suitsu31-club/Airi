import { fail } from '@sveltejs/kit';
import { ApplicationServiceDefinition } from 'app-protobuf/connection/api/application';
import { applicationForm, sampleConfig, samlFormValues } from '#lib/applications.js';
import type { FormError } from '#lib/form-error.js';
import { refusedForm } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions } from './$types';

export const actions = {
	/**
	 * Create the application. An OIDC client's first secret (confidential
	 * clients only) is in this response only, with the settings for its
	 * relying party; a SAML application gets this identity provider's
	 * metadata URL and endpoints; a proxy application the forward-auth
	 * endpoints.
	 */
	create: async ({ locals, request }) => {
		const form = applicationForm(await request.formData());
		if (form === null) return fail(400, { error: 'invalid' } satisfies FormError);
		const applications = locals.grpc.api(ApplicationServiceDefinition);
		try {
			// The provider first: once created, the secret must reach the page.
			const provider = await applications.getProviderInfo({});
			const { application, clientSecret } = await applications.createApplication(form);
			const id = application?.id ?? '';
			if (form.oidc !== undefined) {
				const clientId = application?.oidc?.clientId ?? id;
				return {
					created: {
						protocol: 'oidc' as const,
						id,
						clientId,
						clientSecret: clientSecret ?? null,
						discoveryUrl: provider.discoveryUrl,
						sample: sampleConfig({
							issuer: provider.issuer,
							discoveryUrl: provider.discoveryUrl,
							clientId,
							clientSecret: clientSecret ?? null,
							redirectUri: form.oidc.redirectUris[0] ?? '',
							scopes: form.oidc.allowedScopes
						})
					}
				};
			}
			if (form.saml !== undefined) {
				return {
					created: {
						protocol: 'saml' as const,
						id,
						entityId: form.saml.entityId,
						idpEntityId: provider.samlEntityId,
						idpMetadataUrl: provider.samlMetadataUrl,
						idpSsoUrl: provider.samlSsoUrl,
						idpSloUrl: provider.samlSloUrl
					}
				};
			}
			return {
				created: {
					protocol: 'proxy' as const,
					id,
					hosts: application?.proxy?.hosts ?? form.proxy?.hosts ?? [],
					forwardAuthEndpoint: provider.forwardAuthEndpoint,
					forwardAuthNginxEndpoint: provider.forwardAuthNginxEndpoint
				}
			};
		} catch (e) {
			return refusedForm(e);
		}
	},
	/** Read SP metadata into the form's SAML fields; nothing is stored until the form is saved. */
	import: async ({ locals, request }) => {
		const xml = field(await request.formData(), 'metadata');
		try {
			const imported = await locals.grpc.api(ApplicationServiceDefinition).importSamlMetadata({ xml });
			return { imported: samlFormValues(imported) };
		} catch (e) {
			return refusedForm(e);
		}
	}
} satisfies Actions;
