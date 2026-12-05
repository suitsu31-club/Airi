import { fail } from '@sveltejs/kit';
import { GroupServiceDefinition } from 'app-protobuf/membership/api/group';
import {
	InvitationServiceDefinition,
	type CreateInvitationRequest
} from 'app-protobuf/membership/api/invitation';
import { ClientError, Status } from 'grpc-client';
import type { FormError } from '#lib/form-error.js';
import { allowed, BAD_WINDOW, dateOf, optional, refused } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

/** How long a new invitation works unless the form says otherwise. */
const DEFAULT_DAYS = 7;

/** The group of `?group=` for an invite link, and when a new invitation expires by default. */
export const load: PageServerLoad = async ({ locals, url }) => {
	const groupId = url.searchParams.get('group');
	const group = groupId ? await allowed(locals.grpc.api(GroupServiceDefinition).getGroup({ groupId })) : null;
	return {
		group: group === null ? null : { id: group.id, name: group.name, slug: group.slug },
		defaultExpiry: new Date(Date.now() + DEFAULT_DAYS * 24 * 60 * 60 * 1000)
	};
};

/**
 * Create the invitation of `kind`; its link is in this response only.
 * FAILED_PRECONDITION: the site's register mode doesn't allow the kind.
 */
async function create(locals: App.Locals, data: FormData, kind: Omit<CreateInvitationRequest, 'expiresAt'>) {
	const expiresAt = dateOf(data, 'expires_at');
	if (expiresAt == null) return BAD_WINDOW();
	try {
		const { link } = await locals.grpc.api(InvitationServiceDefinition).createInvitation({ expiresAt, ...kind });
		return { link, expiresAt };
	} catch (e) {
		if (e instanceof ClientError && e.code === Status.FAILED_PRECONDITION) {
			return fail(409, { error: 'register_mode' } satisfies FormError);
		}
		return refused(e);
	}
}

export const actions = {
	/** An invitation for one person, which creates their member now. */
	individual: async ({ locals, request }) => {
		const data = await request.formData();
		return create(locals, data, {
			individual: {
				email: optional(data, 'email'),
				username: optional(data, 'username'),
				displayName: optional(data, 'display_name'),
				memberships: [],
				groupGrants: [],
				organizationGrants: []
			}
		});
	},
	/** A link to share: each redemption creates a member who joins the group. */
	public: async ({ locals, request }) => {
		const data = await request.formData();
		const groupId = field(data, 'group_id');
		const maxUses = optional(data, 'max_uses');
		const max = maxUses === undefined ? undefined : Number(maxUses);
		if (groupId === '' || (max !== undefined && !(Number.isInteger(max) && max >= 1))) {
			return fail(400, { error: 'invalid' } satisfies FormError);
		}
		return create(locals, data, { public: { groupId, maxUses: max } });
	}
} satisfies Actions;
