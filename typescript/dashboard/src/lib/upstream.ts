import { m } from '#lib/paraglide/messages.js';

/**
 * The sentence for how an upstream authorization ended: the `upstream`
 * query parameter app-server's callback adds (`proto/auth/edge/upstream.proto`).
 */
export function upstreamMessage(outcome: string): string {
	switch (outcome) {
		case 'accepted':
			return m.upstream_accepted();
		case 'rejected':
			return m.upstream_rejected();
		case 'taken':
			return m.upstream_taken();
		case 'cancelled':
			return m.upstream_cancelled();
		default:
			return m.upstream_failed();
	}
}
