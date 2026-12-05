import { error } from '@sveltejs/kit';
import { AuditServiceDefinition } from 'app-protobuf/auth/api/audit';
import { pageOf } from '#lib/server/admin.js';
import { deviceOf } from '#lib/user-agent.js';
import type { PageServerLoad } from './$types';

/** What happened to the member's account, newest first. */
export const load: PageServerLoad = async ({ locals, url }) => {
	if (locals.member === null) error(401, 'Not signed in');
	const listed = await locals.grpc.api(AuditServiceDefinition).listOwnActivity({ page: pageOf(url) });
	return {
		records: listed.records.map((record) => ({
			id: record.id,
			occurredAt: (record.occurredAt ?? new Date(0)).toISOString(),
			action: record.action,
			actor: null,
			subject: null,
			ip: record.ip ?? null,
			device: record.userAgent === undefined ? '' : deviceOf(record.userAgent),
			details: JSON.stringify(record.details ?? {})
		})),
		nextPage: listed.nextPageToken || null
	};
};
