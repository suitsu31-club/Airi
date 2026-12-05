import {
	InvitationKind,
	InvitationServiceDefinition,
	InvitationStatus
} from 'app-protobuf/membership/api/invitation';
import { attempt, groupNames, memberNames, pageOf, required, subjectViews } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

const STATUSES = {
	[InvitationStatus.PENDING]: 'pending',
	[InvitationStatus.ACCEPTED]: 'accepted',
	[InvitationStatus.EXPIRED]: 'expired',
	[InvitationStatus.REVOKED]: 'revoked',
	[InvitationStatus.USED_UP]: 'used_up'
} as const satisfies Partial<Record<InvitationStatus, string>>;

/** Invitations, newest first, with whom each is for and who created it. */
export const load: PageServerLoad = async ({ locals, url }) => {
	const listed = await required(
		locals.grpc.api(InvitationServiceDefinition).listInvitations({ page: pageOf(url) })
	);
	const { invitations } = listed;
	const [members, groups, creators] = await Promise.all([
		memberNames(
			locals.grpc,
			invitations.flatMap(({ memberId }) => memberId ?? [])
		),
		groupNames(
			locals.grpc,
			invitations.flatMap(({ groupId }) => groupId ?? [])
		),
		subjectViews(
			locals.grpc,
			invitations.map(({ createdBy }) => createdBy)
		)
	]);
	return {
		invitations: invitations.map((invitation, i) => ({
			id: invitation.id,
			kind: invitation.kind === InvitationKind.PUBLIC ? ('public' as const) : ('individual' as const),
			status: STATUSES[invitation.status as keyof typeof STATUSES] ?? null,
			member:
				invitation.memberId === undefined
					? null
					: { id: invitation.memberId, name: members.get(invitation.memberId) ?? invitation.memberId },
			group:
				invitation.groupId === undefined
					? null
					: { id: invitation.groupId, name: groups.get(invitation.groupId) ?? invitation.groupId },
			useCount: invitation.useCount,
			maxUses: invitation.maxUses ?? null,
			expiresAt: invitation.expiresAt ?? null,
			createdAt: invitation.createdAt ?? null,
			createdBy: creators[i]
		})),
		nextPage: listed.nextPageToken || null
	};
};

export const actions = {
	revoke: async ({ locals, request }) => {
		const invitationId = field(await request.formData(), 'invitation_id');
		return attempt(async () => {
			await locals.grpc.api(InvitationServiceDefinition).revokeInvitation({ invitationId });
			return { done: 'revoked' as const };
		});
	}
} satisfies Actions;
