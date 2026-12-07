import { WebhookServiceDefinition } from 'app-protobuf/connection/api/webhook';
import { refusedForm, required } from '#lib/server/admin.js';
import { endpointForm, endpointView } from '#lib/server/webhooks.js';
import type { Actions, PageServerLoad } from './$types';

/** The event types an endpoint can subscribe to, and every endpoint, which streams in after the page. */
export const load: PageServerLoad = async ({ locals }) => {
	const webhooks = locals.grpc.api(WebhookServiceDefinition);
	// Awaited first: a failure here must not leave the streamed list's rejection unhandled.
	const { eventTypes } = await required(webhooks.listWebhookEventTypes({}));
	return {
		eventTypes,
		endpoints: required(webhooks.listWebhookEndpoints({})).then(({ endpoints }) => endpoints.map(endpointView))
	};
};

export const actions = {
	/** Register an enabled endpoint; its signing secret is in this response only. */
	create: async ({ locals, request }) => {
		const form = endpointForm(await request.formData());
		try {
			const { endpoint, secret } = await locals.grpc.api(WebhookServiceDefinition).createWebhookEndpoint(form);
			return { created: { id: endpoint?.id ?? '', url: form.url, secret } };
		} catch (e) {
			return refusedForm(e);
		}
	}
} satisfies Actions;
