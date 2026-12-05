import { m } from '#lib/paraglide/messages.js';

/** Why a form action failed, as the page explains it. */
export type FormErrorCode =
	| 'rejected'
	| 'rate_limited'
	| 'expired'
	| 'invalid'
	| 'refused'
	| 'not_activated'
	| 'passwords_differ'
	| 'unavailable'
	| 'already_requested'
	| 'group_closed'
	| 'other_member'
	| 'passkey_failed'
	| 'denied'
	| 'not_found'
	| 'conflict'
	| 'no_such_member'
	| 'register_mode'
	| 'last_method'
	| 'provider_in_use'
	| 'confirm_origin'
	| 'no_login_key';

/** What a failed form action returns (`fail(status, FormError)`). */
export type FormError = {
	error: FormErrorCode;
	/** Seconds to wait, for `rate_limited`, when app-server said. */
	retryAfter?: number;
	/** A message from app-server to show as is, such as the password rule. */
	detail?: string;
};

/** The sentence a page shows for `e`. */
export function formErrorMessage(e: FormError): string {
	switch (e.error) {
		case 'rejected':
			return m.error_rejected();
		case 'rate_limited':
			return e.retryAfter === undefined
				? m.error_rate_limited_unknown()
				: m.error_rate_limited({ minutes: Math.max(1, Math.ceil(e.retryAfter / 60)) });
		case 'expired':
			return m.error_expired();
		case 'invalid':
			return e.detail ?? m.error_invalid();
		case 'refused':
			return m.error_refused();
		case 'not_activated':
			return m.error_not_activated();
		case 'passwords_differ':
			return m.error_passwords_differ();
		case 'unavailable':
			return m.error_unavailable();
		case 'already_requested':
			return m.error_already_requested();
		case 'group_closed':
			return m.error_group_closed();
		case 'other_member':
			return m.error_other_member();
		case 'passkey_failed':
			return m.error_passkey_failed();
		case 'denied':
			return m.error_denied();
		case 'not_found':
			return m.error_not_found();
		case 'conflict':
			return m.error_conflict();
		case 'no_such_member':
			return m.error_no_such_member();
		case 'register_mode':
			return m.error_register_mode();
		case 'last_method':
			return m.error_last_method();
		case 'provider_in_use':
			return m.error_provider_in_use();
		case 'confirm_origin':
			return m.error_confirm_origin();
		case 'no_login_key':
			return m.error_no_login_key();
	}
}
