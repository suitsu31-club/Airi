import { error, fail } from '@sveltejs/kit';
import { InboxServiceDefinition } from 'app-protobuf/notification/api/inbox';
import { Category, PreferenceServiceDefinition } from 'app-protobuf/notification/api/preference';
import type { FormError } from '#lib/form-error.js';
import { attempt, pageOf, required } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

const CATEGORIES = {
	[Category.SECURITY]: 'security',
	[Category.MEMBERSHIP]: 'membership',
	[Category.ADMINISTRATION]: 'administration'
} as const satisfies Partial<Record<Category, string>>;

const CATEGORY_OF = new Map(
	Object.entries(CATEGORIES).map(([category, name]): [string, Category] => [name, Number(category)])
);

/** A preference as its `<select>` holds it: unset is each kind's default. */
type Setting = 'default' | 'on' | 'off';

function settingOf(enabled: boolean | undefined): Setting {
	if (enabled === undefined) return 'default';
	return enabled ? 'on' : 'off';
}

/** The member's notice preferences, and a page of its inbox, which streams in after the page. */
export const load: PageServerLoad = async ({ locals, url }) => {
	if (locals.member === null) error(401, 'Not signed in');
	// Awaited: the preference forms open with these values. The inbox starts
	// after, so a failure here leaves no stream unhandled.
	const preferences = await locals.grpc.api(PreferenceServiceDefinition).getPreferences({});
	const inbox = required(locals.grpc.api(InboxServiceDefinition).listInboxItems({ page: pageOf(url) })).then(
		({ items, nextPageToken }) => ({
			items: items.map(({ id, title, body, createdAt, readAt }) => ({
				id,
				title,
				body,
				createdAt: createdAt ?? null,
				unread: readAt === undefined
			})),
			nextPage: nextPageToken || null
		})
	);
	return {
		preferences: preferences.categories.flatMap(({ category, channels }) => {
			const name = CATEGORIES[category as keyof typeof CATEGORIES];
			if (name === undefined) return [];
			return channels.map(({ channel, enabled }) => ({
				category: name,
				channel,
				setting: settingOf(enabled)
			}));
		}),
		inbox
	};
};

export const actions = {
	preference: async ({ locals, request }) => {
		const data = await request.formData();
		const category = CATEGORY_OF.get(field(data, 'category'));
		const setting = field(data, 'setting');
		if (category === undefined || !['default', 'on', 'off'].includes(setting)) {
			return fail(400, { error: 'invalid' } satisfies FormError);
		}
		const channel = field(data, 'channel');
		return attempt(async () => {
			await locals.grpc
				.api(PreferenceServiceDefinition)
				.setPreference({ category, channel, enabled: setting === 'default' ? undefined : setting === 'on' });
			return { done: 'saved' as const };
		});
	},
	read: async ({ locals, request }) => {
		const itemId = field(await request.formData(), 'item_id');
		return attempt(async () => {
			await locals.grpc.api(InboxServiceDefinition).markInboxItemRead({ itemId });
			return { done: 'read' as const };
		});
	},
	read_all: async ({ locals }) =>
		attempt(async () => {
			const { marked } = await locals.grpc.api(InboxServiceDefinition).markAllInboxItemsRead({});
			return { marked };
		})
} satisfies Actions;
