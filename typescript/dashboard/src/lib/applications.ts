/**
 * The admin console's applications, on the web server's side: reading the
 * application form, and the settings a relying party is configured with.
 * Imported by `+page.server.ts` files only (it reads forms with the server's
 * helpers).
 */
import { fail, type ActionFailure } from '@sveltejs/kit';
import {
	ClientType,
	ConsentPolicy,
	type Application,
	type OidcClientSettings,
	type ProxySettings,
	SamlAttributeNameFormat,
	SamlNameIdFormat,
	SamlSloBinding,
	type SamlAttribute,
	type SamlSettings
} from 'app-protobuf/connection/api/application';
import { ClientError, Status } from 'grpc-client';
import type { FormError } from '#lib/form-error.js';
import { m } from '#lib/paraglide/messages.js';
import { optional, refused } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';

/** The failure of an application form app-server refused: INVALID_ARGUMENT is a bad value. */
export function refusedForm(e: unknown): ActionFailure<FormError> {
	if (e instanceof ClientError && e.code === Status.INVALID_ARGUMENT) return fail(400, { error: 'invalid' });
	return refused(e);
}

export type ProtocolName = 'oidc' | 'proxy' | 'saml';
export type ClientTypeName = 'confidential' | 'public';
export type ConsentPolicyName = 'explicit' | 'first_party';

/** How members sign in to `application`: OpenID Connect, SAML 2.0, or through a forward-auth proxy. */
export function protocolOf(application: Application): ProtocolName {
	if (application.saml !== undefined) return 'saml';
	return application.proxy === undefined ? 'oidc' : 'proxy';
}

/** An application as its form shows it. */
export interface ApplicationFormValues {
	name: string;
	protocol: ProtocolName;
	/** The hosts a proxy application protects; empty for an OIDC one. */
	hosts: string[];
	iconUrl: string;
	launchUrl: string;
	clientType: ClientTypeName;
	redirectUris: string[];
	postLogoutRedirectUris: string[];
	allowedScopes: string[];
	consentPolicy: ConsentPolicyName;
	accessTokenLifetimeSecs: number;
	idTokenLifetimeSecs: number;
	refreshTokenLifetimeSecs: number;
	groupsClaim: string;
	rolesClaim: string;
	groupFilter: string[];
	profileInIdToken: boolean;
	backchannelLogoutUri: string;
	/** A SAML application's settings; empty for the others. */
	saml: SamlFormValues;
}

/** `application` as its form shows it. */
export function formValues(application: Application): ApplicationFormValues {
	const oidc = application.oidc;
	return {
		name: application.name,
		protocol: protocolOf(application),
		hosts: application.proxy?.hosts ?? [],
		iconUrl: application.iconUrl ?? '',
		launchUrl: application.launchUrl ?? '',
		clientType: oidc?.clientType === ClientType.PUBLIC ? 'public' : 'confidential',
		redirectUris: oidc?.redirectUris ?? [],
		postLogoutRedirectUris: oidc?.postLogoutRedirectUris ?? [],
		allowedScopes: oidc?.allowedScopes ?? [],
		consentPolicy: oidc?.consentPolicy === ConsentPolicy.FIRST_PARTY ? 'first_party' : 'explicit',
		accessTokenLifetimeSecs: oidc?.accessTokenLifetimeSecs ?? 0,
		idTokenLifetimeSecs: oidc?.idTokenLifetimeSecs ?? 0,
		refreshTokenLifetimeSecs: oidc?.refreshTokenLifetimeSecs ?? 0,
		groupsClaim: oidc?.groupsClaim ?? 'groups',
		rolesClaim: oidc?.rolesClaim ?? 'roles',
		groupFilter: oidc?.groupFilter ?? [],
		profileInIdToken: oidc?.profileInIdToken ?? false,
		backchannelLogoutUri: oidc?.backchannelLogoutUri ?? '',
		saml: samlFormValues(application.saml)
	};
}

/** What the application form gives, as the RPCs take it. */
export interface ApplicationForm {
	name: string;
	iconUrl: string | undefined;
	launchUrl: string | undefined;
	clientType: ClientType;
	/** Exactly one of the three is set: the settings of the application's protocol. */
	oidc: OidcClientSettings | undefined;
	proxy: ProxySettings | undefined;
	saml: SamlSettings | undefined;
}

export type NameIdFormatName = 'persistent' | 'email_address' | 'transient';

/** A SAML service provider as the application form shows it. */
export interface SamlFormValues {
	entityId: string;
	acsUrls: string[];
	nameIdFormat: NameIdFormatName;
	/** One per line: `name source`, then ` uri` or ` basic` unless the name format is unspecified. */
	attributes: string[];
	/** PEM; empty when there is none. */
	spCertificate: string;
	/** Where logout responses go; empty when there is none. */
	sloUrl: string;
	sloBinding: 'redirect' | 'post';
}

/** The attribute name formats an attribute line may end with. */
const ATTRIBUTE_FORMATS: Partial<Record<SamlAttributeNameFormat, string>> = {
	[SamlAttributeNameFormat.URI]: 'uri',
	[SamlAttributeNameFormat.BASIC]: 'basic'
};

/** `attribute` as a line of the attributes field. */
function attributeLine({ name, source, nameFormat }: SamlAttribute): string {
	const format = ATTRIBUTE_FORMATS[nameFormat];
	return format === undefined ? `${name} ${source}` : `${name} ${source} ${format}`;
}

/** `saml` (stored, or read from SP metadata) as the application form shows it. */
export function samlFormValues(saml: SamlSettings | undefined): SamlFormValues {
	return {
		entityId: saml?.entityId ?? '',
		acsUrls: saml?.acsUrls ?? [],
		nameIdFormat:
			saml?.nameIdFormat === SamlNameIdFormat.EMAIL_ADDRESS
				? 'email_address'
				: saml?.nameIdFormat === SamlNameIdFormat.TRANSIENT
					? 'transient'
					: 'persistent',
		attributes: (saml?.attributes ?? []).map(attributeLine),
		spCertificate: saml?.spCertificate ?? '',
		sloUrl: saml?.sloUrl ?? '',
		sloBinding: saml?.sloBinding === SamlSloBinding.POST ? 'post' : 'redirect'
	};
}

/** The attributes field's lines as the RPCs take them; `null` when a line is not `name source[ uri|basic]`. */
function samlAttributes(data: FormData): SamlAttribute[] | null {
	const attributes: SamlAttribute[] = [];
	for (const line of lines(data, 'attributes')) {
		const [name = '', source = '', format, ...rest] = line.split(/\s+/);
		if (source === '' || rest.length > 0) return null;
		const nameFormat =
			format === undefined
				? SamlAttributeNameFormat.UNSPECIFIED
				: format === 'uri'
					? SamlAttributeNameFormat.URI
					: format === 'basic'
						? SamlAttributeNameFormat.BASIC
						: null;
		if (nameFormat === null) return null;
		attributes.push({ name, source, nameFormat });
	}
	return attributes;
}

/** The lines of a textarea field, trimmed, without blank ones. */
function lines(data: FormData, name: string): string[] {
	return field(data, name)
		.split(/\r?\n/)
		.map((line) => line.trim())
		.filter((line) => line !== '');
}

/** An optional whole number of seconds; `null` when it is not one. */
function seconds(data: FormData, name: string): number | undefined | null {
	const value = optional(data, name);
	if (value === undefined) return undefined;
	const secs = Number(value);
	return Number.isInteger(secs) && secs >= 1 ? secs : null;
}

/**
 * The application form's values, for the protocol its `protocol` field
 * names; `null` when a lifetime is not a whole number of seconds or a SAML
 * attribute line is malformed.
 */
export function applicationForm(data: FormData): ApplicationForm | null {
	const name = field(data, 'name').trim();
	const iconUrl = optional(data, 'icon_url');
	const launchUrl = optional(data, 'launch_url');
	if (field(data, 'protocol') === 'saml') {
		const attributes = samlAttributes(data);
		if (attributes === null) return null;
		const nameIdFormat = field(data, 'name_id_format');
		return {
			name,
			iconUrl,
			launchUrl,
			clientType: ClientType.UNSPECIFIED,
			oidc: undefined,
			proxy: undefined,
			saml: {
				entityId: field(data, 'entity_id').trim(),
				acsUrls: lines(data, 'acs_urls'),
				nameIdFormat:
					nameIdFormat === 'email_address'
						? SamlNameIdFormat.EMAIL_ADDRESS
						: nameIdFormat === 'transient'
							? SamlNameIdFormat.TRANSIENT
							: SamlNameIdFormat.PERSISTENT,
				attributes,
				spCertificate: optional(data, 'sp_certificate'),
				sloUrl: optional(data, 'slo_url'),
				sloBinding: field(data, 'slo_binding') === 'post' ? SamlSloBinding.POST : SamlSloBinding.REDIRECT
			}
		};
	}
	if (field(data, 'protocol') === 'proxy') {
		return {
			name,
			iconUrl,
			launchUrl,
			clientType: ClientType.UNSPECIFIED,
			oidc: undefined,
			saml: undefined,
			// Browsers send `Host` in lower case.
			proxy: { hosts: lines(data, 'hosts').map((host) => host.toLowerCase()) }
		};
	}
	const accessTokenLifetimeSecs = seconds(data, 'access_token_lifetime_secs');
	const idTokenLifetimeSecs = seconds(data, 'id_token_lifetime_secs');
	const refreshTokenLifetimeSecs = seconds(data, 'refresh_token_lifetime_secs');
	if (accessTokenLifetimeSecs === null || idTokenLifetimeSecs === null || refreshTokenLifetimeSecs === null) {
		return null;
	}
	const scopes = data.getAll('scopes').filter((scope) => typeof scope === 'string');
	return {
		name,
		iconUrl,
		launchUrl,
		clientType: field(data, 'client_type') === 'public' ? ClientType.PUBLIC : ClientType.CONFIDENTIAL,
		oidc: {
			redirectUris: lines(data, 'redirect_uris'),
			postLogoutRedirectUris: lines(data, 'post_logout_redirect_uris'),
			allowedScopes: ['openid', ...scopes.filter((scope) => scope !== 'openid')],
			accessTokenLifetimeSecs,
			idTokenLifetimeSecs,
			refreshTokenLifetimeSecs,
			consentPolicy:
				field(data, 'consent_policy') === 'first_party' ? ConsentPolicy.FIRST_PARTY : ConsentPolicy.EXPLICIT,
			groupsClaim: optional(data, 'groups_claim'),
			rolesClaim: optional(data, 'roles_claim'),
			groupFilter: lines(data, 'group_filter'),
			profileInIdToken: data.get('profile_in_id_token') === 'true',
			backchannelLogoutUri: optional(data, 'backchannel_logout_uri')
		},
		proxy: undefined,
		saml: undefined
	};
}

/** What a relying party needs to sign members in through an application. */
export interface SampleConfigInput {
	issuer: string;
	discoveryUrl: string;
	clientId: string;
	/** `null` when it is not shown: a public client, or one already created. */
	clientSecret: string | null;
	redirectUri: string;
	scopes: string[];
}

/** The settings of a relying party for an application, as environment variables. */
export function sampleConfig({
	issuer,
	discoveryUrl,
	clientId,
	clientSecret,
	redirectUri,
	scopes
}: SampleConfigInput): string {
	return [
		`OIDC_ISSUER=${issuer}`,
		`OIDC_DISCOVERY_URL=${discoveryUrl}`,
		`OIDC_CLIENT_ID=${clientId}`,
		`OIDC_CLIENT_SECRET=${clientSecret ?? m.application_secret_placeholder()}`,
		`OIDC_REDIRECT_URI=${redirectUri}`,
		`OIDC_SCOPES=${scopes.join(' ')}`,
		'OIDC_PKCE_METHOD=S256'
	].join('\n');
}
