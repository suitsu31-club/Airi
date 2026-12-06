import { m } from '#lib/paraglide/messages.js';

const SCOPE_LABELS = new Map<string, () => string>([
	['openid', m.oauth_scope_openid],
	['profile', m.oauth_scope_profile],
	['email', m.oauth_scope_email],
	['groups', m.oauth_scope_groups],
	['roles', m.oauth_scope_roles],
	['offline_access', m.oauth_scope_offline_access]
]);

/** What granting `scope` lets an application do; a scope without a text is shown as is. */
export function scopeLabel(scope: string): string {
	return SCOPE_LABELS.get(scope)?.() ?? scope;
}

const ERROR_MESSAGES = new Map<string, () => string>([
	['unknown_client', m.oauth_error_unknown_client],
	['invalid_redirect_uri', m.oauth_error_invalid_redirect_uri],
	['invalid_request', m.oauth_error_invalid_request],
	['request_expired', m.oauth_error_request_expired],
	['invalid_post_logout_redirect_uri', m.oauth_error_invalid_post_logout_redirect_uri]
]);

/** Why a request can't go back to its application, by the error page's `?error=` code. */
export function errorMessage(code: string | null): string {
	return (code === null ? undefined : ERROR_MESSAGES.get(code))?.() ?? m.oauth_error_unknown();
}
