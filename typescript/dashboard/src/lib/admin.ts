/**
 * What the admin console's pages share on both sides: the shapes the server
 * hands them, and how they show dates. Dates are shown and entered in UTC,
 * so a page reads the same on the server and in every browser.
 */
import { getLocale } from '#lib/paraglide/runtime.js';

export type MemberStateName = 'invited' | 'active' | 'suspended' | 'deleted';

/** A member or service account, with the name to show for it. */
export interface SubjectView {
	kind: 'member' | 'service_account';
	id: string;
	name: string;
}

/** A validity window; an unset side is open. */
export interface WindowView {
	validFrom?: Date | undefined;
	validUntil?: Date | undefined;
}

/** A group in a tree of groups. */
export interface TreeGroup {
	id: string;
	name: string;
	slug: string;
}

/** A page of the groups under one group, or of the top of the tree. */
export interface TreePage {
	groups: TreeGroup[];
	/** The token of the next page; `null` on the last. */
	next: string | null;
}

/** `date` for the reader, in UTC. */
export function formatDate(date: Date): string {
	return date.toLocaleString(getLocale(), {
		year: 'numeric',
		month: 'short',
		day: 'numeric',
		hour: '2-digit',
		minute: '2-digit',
		timeZone: 'UTC',
		timeZoneName: 'short'
	});
}

/** `date` as the value of a `datetime-local` input, in UTC. */
export function dateInputValue(date: Date | undefined): string {
	return date === undefined ? '' : date.toISOString().slice(0, 16);
}
