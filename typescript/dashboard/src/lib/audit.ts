import { m } from '#lib/paraglide/messages.js';

/** Every audit action app-server records, for the audit log's filter. */
export const AUDIT_ACTIONS: string[] = [
	'auth.sign_in.succeeded',
	'auth.step_up.succeeded',
	'auth.sign_in.failed',
	'auth.sign_in.refused',
	'auth.sign_in.locked',
	'auth.session.revoked',
	'auth.passkey.added',
	'auth.passkey.removed',
	'auth.password.set',
	'auth.totp.enrolled',
	'auth.totp.removed',
	'auth.recovery_codes.regenerated',
	'auth.upstream_identity.linked',
	'auth.upstream_identity.unlinked',
	'auth.contact_address.verified',
	'auth.service_account_secret.created',
	'auth.service_account_secret.rotated',
	'auth.service_account_secret.revoked',
	'auth.upstream_provider.created',
	'auth.upstream_provider.updated',
	'auth.upstream_provider.deleted',
	'auth.enrolment_link.issued',
	'base.config.changed',
	'connection.consent.revoked'
];

/** The name a page shows for the audit action `action`; an unknown one as is. */
export function actionLabel(action: string): string {
	switch (action) {
		case 'auth.sign_in.succeeded':
			return m.audit_action_auth_sign_in_succeeded();
		case 'auth.step_up.succeeded':
			return m.audit_action_auth_step_up_succeeded();
		case 'auth.sign_in.failed':
			return m.audit_action_auth_sign_in_failed();
		case 'auth.sign_in.refused':
			return m.audit_action_auth_sign_in_refused();
		case 'auth.sign_in.locked':
			return m.audit_action_auth_sign_in_locked();
		case 'auth.session.revoked':
			return m.audit_action_auth_session_revoked();
		case 'auth.passkey.added':
			return m.audit_action_auth_passkey_added();
		case 'auth.passkey.removed':
			return m.audit_action_auth_passkey_removed();
		case 'auth.password.set':
			return m.audit_action_auth_password_set();
		case 'auth.totp.enrolled':
			return m.audit_action_auth_totp_enrolled();
		case 'auth.totp.removed':
			return m.audit_action_auth_totp_removed();
		case 'auth.recovery_codes.regenerated':
			return m.audit_action_auth_recovery_codes_regenerated();
		case 'auth.upstream_identity.linked':
			return m.audit_action_auth_upstream_identity_linked();
		case 'auth.upstream_identity.unlinked':
			return m.audit_action_auth_upstream_identity_unlinked();
		case 'auth.contact_address.verified':
			return m.audit_action_auth_contact_address_verified();
		case 'auth.service_account_secret.created':
			return m.audit_action_auth_service_account_secret_created();
		case 'auth.service_account_secret.rotated':
			return m.audit_action_auth_service_account_secret_rotated();
		case 'auth.service_account_secret.revoked':
			return m.audit_action_auth_service_account_secret_revoked();
		case 'auth.upstream_provider.created':
			return m.audit_action_auth_upstream_provider_created();
		case 'auth.upstream_provider.updated':
			return m.audit_action_auth_upstream_provider_updated();
		case 'auth.upstream_provider.deleted':
			return m.audit_action_auth_upstream_provider_deleted();
		case 'auth.enrolment_link.issued':
			return m.audit_action_auth_enrolment_link_issued();
		case 'base.config.changed':
			return m.audit_action_base_config_changed();
		case 'connection.consent.revoked':
			return m.audit_action_connection_consent_revoked();
		default:
			return action;
	}
}
