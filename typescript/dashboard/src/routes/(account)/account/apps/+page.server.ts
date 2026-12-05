import { error } from '@sveltejs/kit';
import { PortalServiceDefinition } from 'app-protobuf/connection/api/portal';
import { attempt, required } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

/**
 * The applications the member may open, and the ones it consented to; both
 * lists stream in after the page.
 */
export const load: PageServerLoad = ({ locals }) => {
	if (locals.member === null) error(401, 'Not signed in');
	const portal = locals.grpc.api(PortalServiceDefinition);
	return {
		// No icons: the CSP blocks external images.
		applications: required(portal.listLaunchableApplications({})).then(({ applications }) =>
			applications.map(({ id, name, launchUrl }) => ({ id, name, launchUrl: launchUrl ?? null }))
		),
		consents: required(portal.listConsents({})).then(({ consents }) =>
			consents.map(({ applicationId, applicationName, scopes, grantedAt }) => ({
				applicationId,
				applicationName,
				scopes,
				grantedAt: grantedAt ?? null
			}))
		)
	};
};

export const actions = {
	revoke: async ({ locals, request }) => {
		const applicationId = field(await request.formData(), 'application_id');
		return attempt(async () => {
			await locals.grpc.api(PortalServiceDefinition).revokeConsent({ applicationId });
			return { done: 'revoked' as const };
		});
	}
} satisfies Actions;
