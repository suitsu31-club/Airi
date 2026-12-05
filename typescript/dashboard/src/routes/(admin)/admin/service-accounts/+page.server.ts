import { redirect } from '@sveltejs/kit';
import { ServiceAccountServiceDefinition, type ServiceAccount } from 'app-protobuf/membership/api/service_account';
import { pageOf, refused, required } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import { accountStateName, accountStateOf } from './state.js';
import type { Actions, PageServerLoad } from './$types';

/**
 * Service accounts matching `q` (a username prefix or part of a display
 * name), in the state `state`; the list streams in after the page.
 */
export const load: PageServerLoad = ({ locals, url }) => {
	const query = url.searchParams.get('q') ?? '';
	const state = accountStateOf(url.searchParams.get('state'));
	return {
		query,
		state: state === undefined ? '' : accountStateName(state),
		listing: required(
			locals.grpc.api(ServiceAccountServiceDefinition).listServiceAccounts({ query, state, page: pageOf(url) })
		).then((listed) => ({
			accounts: listed.serviceAccounts.map((account) => ({
				id: account.id,
				name: account.displayName || account.username,
				username: account.username,
				state: accountStateName(account.state),
				createdAt: account.createdAt ?? null
			})),
			nextPage: listed.nextPageToken || null
		}))
	};
};

export const actions = {
	/** Create a service account, then show it. */
	create: async ({ locals, request }) => {
		const data = await request.formData();
		let created: ServiceAccount;
		try {
			created = await locals.grpc.api(ServiceAccountServiceDefinition).createServiceAccount({
				username: field(data, 'username').trim(),
				displayName: field(data, 'display_name').trim()
			});
		} catch (e) {
			return refused(e);
		}
		redirect(303, `/admin/service-accounts/${created.id}`);
	}
} satisfies Actions;
