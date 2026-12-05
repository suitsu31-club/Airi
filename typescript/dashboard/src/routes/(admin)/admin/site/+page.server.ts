import { fail } from '@sveltejs/kit';
import { RegisterMode, SiteSettingsServiceDefinition } from 'app-protobuf/membership/api/site';
import { ClientError, Status } from 'grpc-client';
import type { FormError } from '#lib/form-error.js';
import { refused, required } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

const REGISTER_MODES = {
	public_available: RegisterMode.PUBLIC_AVAILABLE,
	only_invited: RegisterMode.ONLY_INVITED,
	close: RegisterMode.CLOSE
} as const;

type RegisterModeName = keyof typeof REGISTER_MODES;

/** The site's settings. */
export const load: PageServerLoad = async ({ locals }) => {
	const settings = await required(locals.grpc.api(SiteSettingsServiceDefinition).getSiteSettings({}));
	const mode = (Object.keys(REGISTER_MODES) as RegisterModeName[]).find(
		(name) => REGISTER_MODES[name] === settings.registerMode
	);
	return {
		settings: {
			siteName: settings.siteName,
			siteDescription: settings.siteDescription,
			registerMode: mode ?? null,
			defaultLocale: settings.defaultLocale,
			webOrigin: settings.webOrigin
		}
	};
};

export const actions = {
	/** Replace every setting; moving the web origin takes `confirm_origin`. */
	update: async ({ locals, request }) => {
		const data = await request.formData();
		const mode = field(data, 'register_mode');
		if (!(mode in REGISTER_MODES)) return fail(400, { error: 'invalid' } satisfies FormError);
		const webOrigin = field(data, 'web_origin').trim();
		const sites = locals.grpc.api(SiteSettingsServiceDefinition);
		try {
			const current = await sites.getSiteSettings({});
			if (webOrigin !== current.webOrigin && field(data, 'confirm_origin') !== 'on') {
				return fail(400, { error: 'confirm_origin' } satisfies FormError);
			}
			await sites.updateSiteSettings({
				settings: {
					siteName: field(data, 'site_name').trim(),
					siteDescription: field(data, 'site_description').trim(),
					registerMode: REGISTER_MODES[mode as RegisterModeName],
					defaultLocale: field(data, 'default_locale').trim(),
					webOrigin
				}
			});
			return { done: 'saved' as const };
		} catch (e) {
			if (e instanceof ClientError && e.code === Status.INVALID_ARGUMENT) {
				return fail(400, { error: 'invalid' } satisfies FormError);
			}
			return refused(e);
		}
	}
} satisfies Actions;
