import { SamlCertificateServiceDefinition, SamlCertificateState } from 'app-protobuf/connection/api/saml_certificate';
import { SigningKeyServiceDefinition, SigningKeyState } from 'app-protobuf/connection/api/signing_key';
import { attempt, required } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

const STATES: Partial<Record<SigningKeyState, 'pending' | 'active' | 'retiring' | 'retired'>> = {
	[SigningKeyState.PENDING]: 'pending',
	[SigningKeyState.ACTIVE]: 'active',
	[SigningKeyState.RETIRING]: 'retiring',
	[SigningKeyState.RETIRED]: 'retired'
};

const SAML_STATES: Partial<Record<SamlCertificateState, 'pending' | 'active' | 'retired'>> = {
	[SamlCertificateState.PENDING]: 'pending',
	[SamlCertificateState.ACTIVE]: 'active',
	[SamlCertificateState.RETIRED]: 'retired'
};

/**
 * Every key that signs ID and access tokens, and every certificate that
 * signs SAML assertions, newest first; they stream in after the page.
 */
export const load: PageServerLoad = ({ locals }) => ({
	keys: required(locals.grpc.api(SigningKeyServiceDefinition).listSigningKeys({})).then(({ keys }) =>
		keys.map((key) => ({
			id: key.id,
			state: STATES[key.state] ?? null,
			createdAt: key.createdAt ?? null,
			activatedAt: key.activatedAt ?? null,
			activatesAt: key.activatesAt ?? null,
			retireAt: key.retireAt ?? null,
			retiredAt: key.retiredAt ?? null
		}))
	),
	samlCertificates: required(locals.grpc.api(SamlCertificateServiceDefinition).listSamlCertificates({})).then(
		({ certificates }) =>
			certificates.map((certificate) => ({
				id: certificate.id,
				state: SAML_STATES[certificate.state] ?? null,
				fingerprint: certificate.sha256Fingerprint,
				pem: certificate.certificatePem,
				notAfter: certificate.notAfter ?? null,
				createdAt: certificate.createdAt ?? null,
				activatedAt: certificate.activatedAt ?? null,
				retiredAt: certificate.retiredAt ?? null
			}))
	)
});

export const actions = {
	/** Create a pending key, unless there is one already. */
	rotate: ({ locals }) =>
		attempt(async () => {
			await locals.grpc.api(SigningKeyServiceDefinition).rotateSigningKey({});
			return { done: 'rotated' as const };
		}),
	/** Publish a pending SAML certificate, unless there is one already. */
	saml_start: ({ locals }) =>
		attempt(async () => {
			await locals.grpc.api(SamlCertificateServiceDefinition).startSamlCertificateRotation({});
			return { done: 'saml_started' as const };
		}),
	/** Make the pending SAML certificate `id` sign, retiring the active one. */
	saml_activate: async ({ locals, request }) => {
		const id = field(await request.formData(), 'id');
		return attempt(async () => {
			await locals.grpc.api(SamlCertificateServiceDefinition).activateSamlCertificate({ id });
			return { done: 'saml_activated' as const };
		});
	},
	/** Delete the pending SAML certificate `id`. */
	saml_cancel: async ({ locals, request }) => {
		const id = field(await request.formData(), 'id');
		return attempt(async () => {
			await locals.grpc.api(SamlCertificateServiceDefinition).cancelSamlCertificateRotation({ id });
			return { done: 'saml_cancelled' as const };
		});
	}
} satisfies Actions;
