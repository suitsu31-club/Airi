import { fail, type ActionFailure } from '@sveltejs/kit';
import {
	MailServiceDefinition,
	MailTransportMode,
	SmtpTlsMode,
	type SmtpLogin
} from 'app-protobuf/notification/api/mail';
import { ClientError, Status } from 'grpc-client';
import type { FormError } from '#lib/form-error.js';
import { attempt, optional, refused, required } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

type ModeName = 'mocked' | 'smtp';
type TlsName = 'starttls' | 'implicit_tls' | 'plaintext';

const MODES: Record<ModeName, MailTransportMode> = {
	mocked: MailTransportMode.MOCKED,
	smtp: MailTransportMode.SMTP
};

const TLS_MODES: Record<TlsName, SmtpTlsMode> = {
	starttls: SmtpTlsMode.STARTTLS,
	implicit_tls: SmtpTlsMode.IMPLICIT_TLS,
	plaintext: SmtpTlsMode.PLAINTEXT
};

/** The name of `value` in `names`; `null` for one the page doesn't know. */
function nameOf<N extends string, V>(names: Record<N, V>, value: V): N | null {
	return (Object.keys(names) as N[]).find((name) => names[name] === value) ?? null;
}

/** The value a form's field `name` names in `names`; `undefined` for anything else. */
function valueOf<N extends string, V>(names: Record<N, V>, data: FormData, name: string): V | undefined {
	const key = field(data, name);
	return Object.hasOwn(names, key) ? names[key as N] : undefined;
}

const INVALID = () => fail(400, { error: 'invalid' } satisfies FormError);

/**
 * The failure of storing a sender's login: app-server can't encrypt it
 * (INTERNAL) without `MAILER_SECRET_KEY`.
 */
function loginRefused(e: unknown): ActionFailure<FormError> {
	if (e instanceof ClientError && e.code === Status.INTERNAL) return fail(500, { error: 'no_login_key' });
	return refused(e);
}

/** The login a form's `username` and `password` give; `undefined` without a username. */
function loginOf(data: FormData): SmtpLogin | undefined {
	const username = field(data, 'username').trim();
	return username === '' ? undefined : { username, password: field(data, 'password') };
}

/** A sender's settings from its form; `null` when the port or TLS mode is not one. */
function senderOf(data: FormData) {
	const port = Number(field(data, 'port'));
	const tlsMode = valueOf(TLS_MODES, data, 'tls_mode');
	if (!Number.isInteger(port) || port < 1 || port > 65535 || tlsMode === undefined) return null;
	return {
		name: field(data, 'name').trim(),
		address: field(data, 'address').trim(),
		host: field(data, 'host').trim(),
		port,
		tlsMode,
		remark: field(data, 'remark').trim()
	};
}

/** The transport, which sender notices go out as, and every sender; the senders stream in after the page. */
export const load: PageServerLoad = async ({ locals }) => {
	const mail = locals.grpc.api(MailServiceDefinition);
	// Awaited first: a failure here must not leave the streamed senders' rejection unhandled.
	const settings = await required(mail.getMailSettings({}));
	return {
		settings: {
			mode: nameOf(MODES, settings.mode),
			noticeSender: settings.noticeSender ?? null,
			secretKeySet: settings.secretKeySet
		},
		senders: required(mail.listMailSenders({})).then(({ senders }) =>
			senders.map((sender) => ({
				id: sender.id,
				name: sender.name,
				address: sender.address,
				host: sender.host,
				port: sender.port,
				tlsMode: nameOf(TLS_MODES, sender.tlsMode),
				remark: sender.remark,
				hasLogin: sender.hasLogin,
				enabled: sender.enabled,
				sendsNotices: sender.sendsNotices
			}))
		)
	};
};

export const actions = {
	/** The transport mode, and the sender notices go out as (empty: none). */
	settings: async ({ locals, request }) => {
		const data = await request.formData();
		const mode = valueOf(MODES, data, 'mode');
		if (mode === undefined) return INVALID();
		return attempt(async () => {
			await locals.grpc
				.api(MailServiceDefinition)
				.updateMailSettings({ mode, noticeSender: optional(data, 'notice_sender') });
			return { done: 'saved' as const };
		});
	},
	create: async ({ locals, request }) => {
		const data = await request.formData();
		const sender = senderOf(data);
		if (sender === null) return INVALID();
		try {
			await locals.grpc
				.api(MailServiceDefinition)
				.createMailSender({ ...sender, login: loginOf(data), enabled: data.has('enabled') });
		} catch (e) {
			return loginRefused(e);
		}
		return { done: 'created' as const };
	},
	update: async ({ locals, request }) => {
		const data = await request.formData();
		const sender = senderOf(data);
		if (sender === null) return INVALID();
		return attempt(async () => {
			await locals.grpc.api(MailServiceDefinition).updateMailSender({ id: field(data, 'id'), ...sender });
			return { done: 'updated' as const };
		});
	},
	/** Enable the sender `id` when `enabled` is `true`, else disable it. */
	enable: async ({ locals, request }) => {
		const data = await request.formData();
		const enabled = field(data, 'enabled') === 'true';
		return attempt(async () => {
			await locals.grpc.api(MailServiceDefinition).setMailSenderEnabled({ id: field(data, 'id'), enabled });
			return { done: enabled ? ('enabled' as const) : ('disabled' as const) };
		});
	},
	/** Set the sender's login; a form without a username removes it. */
	login: async ({ locals, request }) => {
		const data = await request.formData();
		try {
			await locals.grpc.api(MailServiceDefinition).setMailSenderLogin({ id: field(data, 'id'), login: loginOf(data) });
		} catch (e) {
			return loginRefused(e);
		}
		return { done: 'login' as const };
	},
	/** One message through the sender now, and what its relay answered. */
	test: async ({ locals, request }) => {
		const data = await request.formData();
		return attempt(async () => {
			const { accepted, reply } = await locals.grpc
				.api(MailServiceDefinition)
				.sendTestEmail({ senderId: field(data, 'id'), toAddress: field(data, 'to_address').trim() });
			return { tested: { accepted, reply } };
		});
	}
} satisfies Actions;
