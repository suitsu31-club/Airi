import { EDGE_SECRET, GRPC_API_URL, GRPC_EDGE_URL } from '$app/env/private';
import { redirect } from '@sveltejs/kit';
import type { Handle, ServerInit } from '@sveltejs/kit/hooks';
import { sequence } from '@sveltejs/kit/hooks';
import { SiteServiceDefinition, type SiteServiceClient } from 'app-protobuf/base/edge/site';
import { connect, type Backend } from 'grpc-client';
import { getTextDirection } from '#lib/paraglide/runtime.js';
import { paraglideMiddleware } from '#lib/paraglide/server.js';
import { resolveSession, SIGN_IN_PAGE } from '#lib/server/session.js';

let backend: Backend;
let site: SiteServiceClient;

export const init: ServerInit = () => {
	if (EDGE_SECRET === undefined) {
		throw new Error('EDGE_SECRET is not set: app-server refuses every edge call without it');
	}
	backend = connect({ apiUrl: GRPC_API_URL, edgeUrl: GRPC_EDGE_URL, edgeSecret: EDGE_SECRET });
	site = backend.as({}).edge(SiteServiceDefinition);
};

/**
 * Load the site's metadata, and serve pages on its `web_origin` only: the
 * session cookie, passkeys and every link app-server sends are bound to that
 * origin. A page asked for on another one (`127.0.0.1` for `localhost`, a
 * DNS-rebound name) moves there; anything else is refused.
 */
const handleSite: Handle = async ({ event, resolve }) => {
	const metadata = await site.getSiteMetadata({});
	if (event.url.origin !== metadata.webOrigin) {
		const { method } = event.request;
		if (method === 'GET' || method === 'HEAD') {
			redirect(308, new URL(event.url.pathname + event.url.search, metadata.webOrigin), {
				external: [metadata.webOrigin]
			});
		}
		return new Response(`This site is served from ${metadata.webOrigin}.`, { status: 421 });
	}
	event.locals.site = metadata;
	return resolve(event);
};

/** Route groups only a signed-in member may open. */
const MEMBERS_ONLY = ['/(account)/', '/(admin)/'];

/**
 * Resolve the session cookie into `locals`, and send a signed-out visitor of
 * a members-only page to sign in, then back. The guard is for the visitor:
 * every `api` call checks the session again.
 */
const handleSession: Handle = async ({ event, resolve }) => {
	const { member, grpc } = await resolveSession(backend, event);
	event.locals.member = member;
	event.locals.grpc = grpc;
	const route = event.route.id;
	if (member === null && route !== null && MEMBERS_ONLY.some((group) => route.startsWith(group))) {
		const returnTo = event.url.pathname + event.url.search;
		redirect(303, `${SIGN_IN_PAGE}?return_to=${encodeURIComponent(returnTo)}`);
	}
	return resolve(event);
};

/**
 * Headers for every response SvelteKit renders. The content security policy
 * is `csp` in vite.config.ts, where SvelteKit can add its script nonce.
 */
const handleSecurityHeaders: Handle = async ({ event, resolve }) => {
	const response = await resolve(event);
	response.headers.set('x-content-type-options', 'nosniff');
	response.headers.set('x-frame-options', 'DENY');
	// Not `no-referrer`: browsers then send `Origin: null` with same-origin
	// form posts, and SvelteKit's CSRF check rejects them.
	response.headers.set('referrer-policy', 'same-origin');
	response.headers.set('cross-origin-opener-policy', 'same-origin');
	if (event.url.protocol === 'https:') {
		response.headers.set('strict-transport-security', 'max-age=63072000');
	}
	return response;
};

const handleParaglide: Handle = ({ event, resolve }) => paraglideMiddleware(event.request, ({ request, locale }) => {
	return resolve({ ...event, request }, {
		transformPageChunk: ({ html }) => html.replace('%paraglide.lang%', locale).replace('%paraglide.dir%', getTextDirection(locale))
	});
});

export const handle: Handle = sequence(handleSecurityHeaders, handleSite, handleSession, handleParaglide);
