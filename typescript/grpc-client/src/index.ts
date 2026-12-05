/**
 * The web server's connection to app-server.
 *
 * app-server serves two gRPC listeners (`bin/app-server/src/worker/grpc.rs`):
 *
 * - `api`: services any authenticated caller may use. A call is made as the
 *   end user, with their session token as `authorization: Bearer`.
 * - `edge`: services only the web server may call. Every call presents the
 *   edge secret as `x-edge-secret` and forwards the end user's address and
 *   user agent (`base::rpc::edge`); the session token, when there is one, as
 *   on `api`.
 *
 * {@link connect} opens one channel per listener for the whole process;
 * {@link Backend.as} binds them to the end user of one request.
 */
import {
	Metadata,
	Status,
	createChannel,
	createClient,
	type Client,
	type CompatServiceDefinition
} from 'nice-grpc';

export { ClientError, Status } from 'nice-grpc';
export type { Client, Metadata } from 'nice-grpc';

/** Where app-server listens, and the secret its edge listener checks. */
export interface BackendConfig {
	/** The `api` listener, e.g. `http://127.0.0.1:50051` (`https://` for TLS). */
	apiUrl: string;
	/** The `edge` listener, e.g. `http://127.0.0.1:50052`. */
	edgeUrl: string;
	/** app-server's `EDGE_SECRET`. */
	edgeSecret: string;
}

/** The person a call is made for, as the web server sees them. */
export interface EndUser {
	/** The session token from the session cookie. */
	sessionToken?: string;
	/** The client's IP address. */
	ip?: string;
	/** The client's `User-Agent`. */
	userAgent?: string;
}

/** Clients that call app-server for one end user. */
export interface Clients {
	/** A client of an `api` service. */
	api<S extends CompatServiceDefinition>(definition: S): Client<S>;
	/** A client of an `edge` service. */
	edge<S extends CompatServiceDefinition>(definition: S): Client<S>;
}

/** The channels to app-server. */
export interface Backend {
	/** Clients for `user`; `{}` when the web server calls on its own behalf. */
	as(user: EndUser): Clients;
}

/** Open the channels; they connect on the first call. */
export function connect(config: BackendConfig): Backend {
	const api = createChannel(config.apiUrl);
	const edge = createChannel(config.edgeUrl);
	return {
		as(user) {
			const apiMetadata = Metadata();
			const edgeMetadata = Metadata({ 'x-edge-secret': config.edgeSecret });
			if (user.sessionToken !== undefined) {
				const authorization = `Bearer ${user.sessionToken}`;
				apiMetadata.set('authorization', authorization);
				edgeMetadata.set('authorization', authorization);
			}
			if (user.ip !== undefined) edgeMetadata.set('x-client-ip', user.ip);
			if (user.userAgent !== undefined) {
				// gRPC metadata takes printable ASCII only; the browser controls
				// this header, and app-server reads it lossily anyway.
				edgeMetadata.set('x-client-user-agent', user.userAgent.replace(/[^\x20-\x7e]/g, '?'));
			}
			return {
				api: (definition) => createClient(definition, api, { '*': { metadata: apiMetadata } }),
				edge: (definition) => createClient(definition, edge, { '*': { metadata: edgeMetadata } })
			};
		}
	};
}

const HTTP_STATUS: Record<Status, number> = {
	[Status.OK]: 200,
	[Status.CANCELLED]: 499,
	[Status.UNKNOWN]: 500,
	[Status.INVALID_ARGUMENT]: 400,
	[Status.DEADLINE_EXCEEDED]: 504,
	[Status.NOT_FOUND]: 404,
	[Status.ALREADY_EXISTS]: 409,
	[Status.PERMISSION_DENIED]: 403,
	[Status.RESOURCE_EXHAUSTED]: 429,
	[Status.FAILED_PRECONDITION]: 400,
	[Status.ABORTED]: 409,
	[Status.OUT_OF_RANGE]: 400,
	[Status.UNIMPLEMENTED]: 501,
	[Status.INTERNAL]: 500,
	[Status.UNAVAILABLE]: 503,
	[Status.DATA_LOSS]: 500,
	[Status.UNAUTHENTICATED]: 401
};

/** The HTTP status of a gRPC status, as `google.rpc.Code` documents it. */
export function httpStatus(code: Status): number {
	return HTTP_STATUS[code];
}

/**
 * The seconds app-server asks to wait, from the `retry-after` trailer it
 * sends with RESOURCE_EXHAUSTED (`base::rpc::RETRY_AFTER_METADATA`). Pass
 * {@link RetryAfter.options} to the call, and read {@link RetryAfter.seconds}
 * after it failed: `undefined` when app-server said nothing, or waiting
 * won't help.
 */
export class RetryAfter {
	seconds: number | undefined;

	readonly options = {
		onTrailer: (trailer: Metadata) => {
			const value = trailer.get('retry-after');
			const seconds = value === undefined ? Number.NaN : Number.parseInt(value, 10);
			this.seconds = Number.isFinite(seconds) && seconds >= 0 ? seconds : undefined;
		}
	};
}
