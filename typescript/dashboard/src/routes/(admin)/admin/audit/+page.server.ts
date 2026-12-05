import { AuditServiceDefinition } from 'app-protobuf/auth/api/audit';
import type { FormErrorCode } from '#lib/form-error.js';
import { memberByUsername, pageOf, required, subjectViews } from '#lib/server/admin.js';
import { deviceOf } from '#lib/user-agent.js';
import type { PageServerLoad } from './$types';

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/**
 * The audit records the filter in the URL matches, newest first: `action`
 * (an action or the start of one), `actor` and `subject` (a username or an
 * ID), `since` and `until` (UTC `datetime-local` values). They stream in
 * after the page, with the `problem` of a filter that matches nothing.
 */
export const load: PageServerLoad = ({ locals, url }) => {
	const filter = Object.fromEntries(
		(['action', 'actor', 'subject', 'since', 'until'] as const).map((name) => [
			name,
			url.searchParams.get(name)?.trim() ?? ''
		])
	) as Record<'action' | 'actor' | 'subject' | 'since' | 'until', string>;

	/** The ID `who` names: itself when an ID, else the member with that username; `null` for none. */
	const idOf = async (who: string): Promise<string | null | undefined> =>
		who === '' ? undefined : UUID.test(who) ? who : ((await memberByUsername(locals.grpc, who))?.id ?? null);

	const listing = async () => {
		const nothing = (problem: FormErrorCode) => ({ problem, records: [], nextPage: null });
		const [actorId, subjectId] = await Promise.all([idOf(filter.actor), idOf(filter.subject)]);
		if (actorId === null || subjectId === null) return nothing('no_such_member');

		const [since, until] = [filter.since, filter.until].map((value) =>
			value === '' ? undefined : new Date(`${value}Z`)
		);
		if ([since, until].some((date) => date !== undefined && Number.isNaN(date.getTime()))) return nothing('invalid');

		const listed = await required(
			locals.grpc.api(AuditServiceDefinition).listAuditRecords({
				actorId,
				subjectId,
				action: filter.action || undefined,
				since,
				until,
				page: pageOf(url)
			})
		);
		const views = await subjectViews(locals.grpc, [
			...listed.records.map(({ actor }) => actor),
			...listed.records.map(({ subject }) => subject)
		]);
		const count = listed.records.length;
		return {
			problem: null,
			records: listed.records.map((record, i) => ({
				id: record.id,
				occurredAt: (record.occurredAt ?? new Date(0)).toISOString(),
				action: record.action,
				actor: views[i],
				subject: views[count + i],
				ip: record.ip ?? null,
				device: record.userAgent === undefined ? '' : deviceOf(record.userAgent),
				details: JSON.stringify(record.details ?? {})
			})),
			nextPage: listed.nextPageToken || null
		};
	};
	return { filter, listing: listing() };
};
