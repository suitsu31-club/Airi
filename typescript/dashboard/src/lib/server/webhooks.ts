/**
 * The admin console's webhook pages, on the web server's side: endpoints
 * and deliveries as the pages show them, and the endpoint form.
 */
import {
	WebhookDeliveryStatus,
	type WebhookDelivery,
	type WebhookEndpoint
} from 'app-protobuf/connection/api/webhook';
import { field } from '#lib/server/sign-in.js';

export type DeliveryStatusName = 'pending' | 'delivered' | 'failed';

const STATUSES: Partial<Record<WebhookDeliveryStatus, DeliveryStatusName>> = {
	[WebhookDeliveryStatus.PENDING]: 'pending',
	[WebhookDeliveryStatus.DELIVERED]: 'delivered',
	[WebhookDeliveryStatus.FAILED]: 'failed'
};

export function endpointView(endpoint: WebhookEndpoint) {
	return {
		id: endpoint.id,
		url: endpoint.url,
		eventTypes: endpoint.eventTypes,
		enabled: endpoint.enabled,
		/** Set while failing deliveries keep it disabled. */
		disabledAt: endpoint.disabledAt ?? null,
		createdAt: endpoint.createdAt ?? null,
		updatedAt: endpoint.updatedAt ?? null
	};
}

/** A delivery as the log shows it; the attempt fields describe the last attempt. */
export function deliveryView(delivery: WebhookDelivery) {
	return {
		eventId: delivery.eventId,
		eventType: delivery.eventType,
		payload: delivery.payload,
		status: STATUSES[delivery.status] ?? null,
		attempts: delivery.attempts,
		nextAttemptAt: delivery.nextAttemptAt ?? null,
		lastAttemptAt: delivery.lastAttemptAt ?? null,
		responseStatus: delivery.responseStatus ?? null,
		durationMs: delivery.durationMs ?? null,
		error: delivery.error ?? null,
		createdAt: delivery.createdAt ?? null
	};
}

/** The URL and event types of an endpoint's form; app-server checks both. */
export function endpointForm(data: FormData) {
	return {
		url: field(data, 'url').trim(),
		eventTypes: data.getAll('event_types').filter((type) => typeof type === 'string')
	};
}
