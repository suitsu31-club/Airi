import { error } from '@sveltejs/kit';
import { AuditServiceDefinition } from 'app-protobuf/auth/api/audit';
import { pageOf, required } from '#lib/server/admin.js';
import { deviceOf } from '#lib/user-agent.js';
import type { PageServerLoad } from './$types';

/** What happened to the member's account, newest first; the list streams in after the page. */
export const load: PageServerLoad = ({ locals, url }) => {
	if (locals.member === null) error(401, 'Not signed in');
	return {
		listing: required(locals.grpc.api(AuditServiceDefinition).listOwnActivity({ page: pageOf(url) })).then(
			(listed) => ({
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
			})
		)
	};
};
