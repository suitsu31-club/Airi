/**
 * The admin console's pages, on the web server's side: thin adapters over
 * the `api` RPCs, which check every permission themselves.
 */
import { error, fail, type ActionFailure } from '@sveltejs/kit';
import type { Subject, Window, PageRequest } from 'app-protobuf/membership/api/common';
import { GroupServiceDefinition } from 'app-protobuf/membership/api/group';
import { MemberServiceDefinition, MemberState, type Member } from 'app-protobuf/membership/api/member';
import { ServiceAccountServiceDefinition } from 'app-protobuf/membership/api/service_account';
import { ClientError, Status, httpStatus, type Clients } from 'grpc-client';
import type { MemberStateName, SubjectView } from '#lib/admin.js';
import type { FormError } from '#lib/form-error.js';
import { m } from '#lib/paraglide/messages.js';
import { field } from '#lib/server/sign-in.js';
import { STEP_UP_REQUIRED } from '#lib/server/step-up.js';

/** Rows per page of a list. */
export const PAGE_SIZE = 50;

/** The page of a list the URL's `param` names; the first page without it. */
export function pageOf(url: URL, param = 'page'): PageRequest {
	return { pageSize: PAGE_SIZE, pageToken: url.searchParams.get(param) ?? '' };
}

/**
 * The result of a call a page can't do without; a refusal is the page's
 * HTTP error, with a message for the reader rather than app-server's.
 */
export async function required<T>(call: Promise<T>): Promise<T> {
	try {
		return await call;
	} catch (e) {
		if (!(e instanceof ClientError)) throw e;
		switch (e.code) {
			case Status.PERMISSION_DENIED:
				error(403, m.error_denied());
			case Status.NOT_FOUND:
				error(404, m.error_not_found());
			default:
				error(httpStatus(e.code));
		}
	}
}

/** The result of a call that shows part of a page; `null` when the member may not make it. */
export async function allowed<T>(call: Promise<T>): Promise<T | null> {
	try {
		return await call;
	} catch (e) {
		if (e instanceof ClientError && e.code === Status.PERMISSION_DENIED) return null;
		throw e;
	}
}

/**
 * The failure an action shows for a call app-server refused; anything else
 * is the request's. app-server's messages are for developers, and
 * INVALID_ARGUMENT means a bad value as often as a state that forbids the
 * change (a group that still has subgroups), so the page explains both.
 */
export function refused(e: unknown): ActionFailure<FormError> {
	if (!(e instanceof ClientError)) throw e;
	switch (e.code) {
		case Status.PERMISSION_DENIED:
			return fail(403, { error: 'denied' });
		case Status.NOT_FOUND:
			return fail(404, { error: 'not_found' });
		case Status.INVALID_ARGUMENT:
		case Status.FAILED_PRECONDITION:
		case Status.ALREADY_EXISTS:
		case Status.ABORTED:
			return fail(409, { error: 'conflict' });
		case Status.RESOURCE_EXHAUSTED:
			return fail(429, { error: 'rate_limited' });
		default:
			throw e;
	}
}

/** Run an action's call; what app-server refuses is the action's failure. */
export async function attempt<T>(call: () => Promise<T>): Promise<T | ActionFailure<FormError>> {
	try {
		return await call();
	} catch (e) {
		return refused(e);
	}
}

/** The failure of a form app-server refused, where INVALID_ARGUMENT is a bad value. */
export function refusedForm(e: unknown): ActionFailure<FormError> {
	if (e instanceof ClientError && e.code === Status.INVALID_ARGUMENT) return fail(400, { error: 'invalid' });
	return refused(e);
}

/**
 * The failure of removing a way to sign in: FAILED_PRECONDITION (other than
 * a missing step-up) means it is the member's last one.
 */
export function lastMethod(e: unknown): ActionFailure<FormError> {
	if (e instanceof ClientError && e.code === Status.FAILED_PRECONDITION && e.details !== STEP_UP_REQUIRED) {
		return fail(409, { error: 'last_method' });
	}
	return refused(e);
}

/** A form's optional text field: `undefined` when empty. */
export function optional(data: FormData, name: string): string | undefined {
	return field(data, name).trim() || undefined;
}

/**
 * The date of a form's `datetime-local` field `name`, entered in UTC:
 * `undefined` when empty, `null` when not a date.
 */
export function dateOf(data: FormData, name: string): Date | undefined | null {
	const value = field(data, name);
	if (value === '') return undefined;
	const date = new Date(`${value}Z`);
	return Number.isNaN(date.getTime()) ? null : date;
}

/**
 * The validity window of a form's `valid_from` and `valid_until` (empty is
 * open); `null` when one is not a date.
 */
export function windowOf(data: FormData): Window | null {
	const validFrom = dateOf(data, 'valid_from');
	const validUntil = dateOf(data, 'valid_until');
	if (validFrom === null || validUntil === null) return null;
	return { validFrom, validUntil };
}

/** The failure of a form whose dates are not dates. */
export const BAD_WINDOW = () => fail(400, { error: 'invalid' } satisfies FormError);

/** The subject a form's hidden `subject_kind` and `subject_id` name. */
export function subjectOf(data: FormData): Subject {
	const id = field(data, 'subject_id');
	return field(data, 'subject_kind') === 'service_account' ? { serviceAccountId: id } : { memberId: id };
}

/** The name a page shows for a member. */
export function memberLabel(member: Member): string {
	return member.displayName || member.username || member.id;
}

const MEMBER_STATES: Partial<Record<MemberState, MemberStateName>> = {
	[MemberState.INVITED]: 'invited',
	[MemberState.ACTIVE]: 'active',
	[MemberState.SUSPENDED]: 'suspended',
	[MemberState.DELETED]: 'deleted'
};

export function memberStateName(state: MemberState): MemberStateName | null {
	return MEMBER_STATES[state] ?? null;
}

/** The member state a page's `state` parameter names. */
export function memberStateOf(name: string | null): MemberState | undefined {
	const entry = Object.entries(MEMBER_STATES).find(([, value]) => value === name);
	return entry === undefined ? undefined : (Number(entry[0]) as MemberState);
}

/**
 * The member named `username`, found through ListMembers, which matches
 * username prefixes; `null` when no member has that username.
 */
export async function memberByUsername(grpc: Clients, username: string): Promise<Member | null> {
	const wanted = username.trim().toLowerCase();
	if (wanted === '') return null;
	const { members } = await grpc
		.api(MemberServiceDefinition)
		.listMembers({ query: wanted, page: { pageSize: 200, pageToken: '' } });
	return members.find((member) => member.username?.toLowerCase() === wanted) ?? null;
}

/** The failure of a form naming no member. */
export const NO_SUCH_MEMBER = () => fail(404, { error: 'no_such_member' } satisfies FormError);

/**
 * Look up the name of each of `ids` with `get`; an ID the member may not
 * read, or that is gone, keeps its ID as its name.
 */
async function names(ids: Iterable<string>, get: (id: string) => Promise<string>): Promise<Map<string, string>> {
	const unique = [...new Set(ids)];
	const found = await Promise.all(
		unique.map(async (id) => {
			try {
				return await get(id);
			} catch (e) {
				if (e instanceof ClientError && (e.code === Status.PERMISSION_DENIED || e.code === Status.NOT_FOUND)) {
					return id;
				}
				throw e;
			}
		})
	);
	return new Map(unique.map((id, i) => [id, found[i]]));
}

/** The names of the groups `ids`. */
export function groupNames(grpc: Clients, ids: Iterable<string>): Promise<Map<string, string>> {
	const groups = grpc.api(GroupServiceDefinition);
	return names(ids, async (id) => (await groups.getGroup({ groupId: id })).name);
}

/** The names of the members `ids`. */
export function memberNames(grpc: Clients, ids: Iterable<string>): Promise<Map<string, string>> {
	const members = grpc.api(MemberServiceDefinition);
	return names(ids, async (id) => memberLabel(await members.getMember({ memberId: id })));
}

/** `subjects` as pages show them, in their order; `null` for an unset one. */
export async function subjectViews(
	grpc: Clients,
	subjects: readonly (Subject | undefined)[]
): Promise<(SubjectView | null)[]> {
	const serviceAccounts = grpc.api(ServiceAccountServiceDefinition);
	const [members, accounts] = await Promise.all([
		memberNames(
			grpc,
			subjects.flatMap((subject) => subject?.memberId ?? [])
		),
		names(
			subjects.flatMap((subject) => subject?.serviceAccountId ?? []),
			async (id) => {
				const account = await serviceAccounts.getServiceAccount({ serviceAccountId: id });
				return account.displayName || account.username;
			}
		)
	]);
	return subjects.map((subject) => {
		if (subject?.memberId) {
			return { kind: 'member', id: subject.memberId, name: members.get(subject.memberId) ?? subject.memberId };
		}
		if (subject?.serviceAccountId) {
			const id = subject.serviceAccountId;
			return { kind: 'service_account', id, name: accounts.get(id) ?? id };
		}
		return null;
	});
}

/** `subject` as pages show it, named by the names a reply carries with it; `null` when unset. */
export function namedSubject(
	subject: Subject | undefined,
	username?: string,
	displayName?: string
): SubjectView | null {
	const kind = subject?.memberId ? 'member' : subject?.serviceAccountId ? 'service_account' : null;
	const id = subject?.memberId || subject?.serviceAccountId;
	if (kind === null || !id) return null;
	return { kind, id, name: displayName || username || id };
}
