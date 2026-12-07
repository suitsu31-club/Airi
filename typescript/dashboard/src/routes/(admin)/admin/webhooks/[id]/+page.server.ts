import { redirect } from '@sveltejs/kit';
import { WebhookServiceDefinition } from 'app-protobuf/connection/api/webhook';
import { attempt, pageOf, refused, refusedForm, required } from '#lib/server/admin.js';
import { deliveryView, endpointForm, endpointView } from '#lib/server/webhooks.js';
import type { Actions, PageServerLoad } from './$types';

/** An endpoint, the event types it can subscribe to, and one page of its delivery log, which streams in after the page. */
export const load: PageServerLoad = async ({ locals, params, url }) => {
	const webhooks = locals.grpc.api(WebhookServiceDefinition);
	// Awaited first: a failure here must not leave the streamed log's rejection unhandled.
	const [endpoint, { eventTypes }] = await Promise.all([
		required(webhooks.getWebhookEndpoint({ id: params.id })),
		required(webhooks.listWebhookEventTypes({}))
	]);
	return {
		endpoint: endpointView(endpoint),
		eventTypes,
		deliveries: required(webhooks.listWebhookDeliveries({ endpointId: params.id, page: pageOf(url) })).then(
			({ deliveries, nextPageToken }) => ({
				deliveries: deliveries.map(deliveryView),
				nextPage: nextPageToken || null
			})
		)
	};
};

export const actions = {
	/** Replace the URL, the event types and whether the endpoint is enabled; its secret stays. */
	update: async ({ locals, params, request }) => {
		const data = await request.formData();
		try {
			await locals.grpc
				.api(WebhookServiceDefinition)
				.updateWebhookEndpoint({ id: params.id, ...endpointForm(data), enabled: data.has('enabled') });
			return { done: 'saved' as const };
		} catch (e) {
			return refusedForm(e);
		}
	},
	/** A fresh signing secret, in this response only; the old one stops at once. */
	rotate: ({ locals, params }) =>
		attempt(async () => {
			const { secret } = await locals.grpc.api(WebhookServiceDefinition).rotateWebhookSecret({ id: params.id });
			return { rotated: { secret } };
		}),
	/** One `webhook.test` delivery now, as logged. */
	test: ({ locals, params }) =>
		attempt(async () => ({
			tested: deliveryView(await locals.grpc.api(WebhookServiceDefinition).sendTestWebhook({ id: params.id }))
		})),
	/** Delete the endpoint with its delivery log. */
	delete: async ({ locals, params }) => {
		try {
			await locals.grpc.api(WebhookServiceDefinition).deleteWebhookEndpoint({ id: params.id });
		} catch (e) {
			return refused(e);
		}
		redirect(303, '/admin/webhooks');
	}
} satisfies Actions;
