import { EDGE_SECRET, GRPC_API_URL, GRPC_EDGE_URL } from '$app/env/private';
import type { Handle, ServerInit } from '@sveltejs/kit/hooks';
import { sequence } from '@sveltejs/kit/hooks';
import { connect, type Backend } from 'grpc-client';
import { getTextDirection } from '#lib/paraglide/runtime.js';
import { paraglideMiddleware } from '#lib/paraglide/server.js';
import { resolveSession } from '#lib/server/session.js';

let backend: Backend;

export const init: ServerInit = () => {
	if (EDGE_SECRET === undefined) {
		throw new Error('EDGE_SECRET is not set: app-server refuses every edge call without it');
	}
	backend = connect({ apiUrl: GRPC_API_URL, edgeUrl: GRPC_EDGE_URL, edgeSecret: EDGE_SECRET });
};

const handleSession: Handle = async ({ event, resolve }) => {
	const { member, grpc } = await resolveSession(backend, event);
	event.locals.member = member;
	event.locals.grpc = grpc;
	return resolve(event);
};

const handleParaglide: Handle = ({ event, resolve }) => paraglideMiddleware(event.request, ({ request, locale }) => {
	return resolve({ ...event, request }, {
		transformPageChunk: ({ html }) => html.replace('%paraglide.lang%', locale).replace('%paraglide.dir%', getTextDirection(locale))
	});
});

export const handle: Handle = sequence(handleSession, handleParaglide);
