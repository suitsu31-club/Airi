<script lang="ts">
	import { resolve } from '$app/paths';
	import { IconMailPlus } from '@tabler/icons-svelte';
	import { can } from '#lib/abilities.js';
	import { formatDate } from '#lib/admin.js';
	import ConfirmForm from '#lib/components/confirm-form.svelte';
	import Deferred from '#lib/components/deferred.svelte';
	import Pager from '#lib/components/pager.svelte';
	import SubjectName from '#lib/components/subject-name.svelte';
	import { Badge, type BadgeVariant } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import { toastResults } from '#lib/toast.svelte.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const mayWrite = $derived(can(data.abilities, 'membership.members.write'));

	const STATUS_LABELS = {
		pending: m.invitation_status_pending,
		accepted: m.invitation_status_accepted,
		expired: m.invitation_status_expired,
		revoked: m.invitation_status_revoked,
		used_up: m.invitation_status_used_up
	};
	const STATUS_VARIANTS: Record<keyof typeof STATUS_LABELS, BadgeVariant> = {
		pending: 'secondary',
		accepted: 'default',
		expired: 'outline',
		revoked: 'destructive',
		used_up: 'outline'
	};

	// A revoked invitation shows its new status in the list.
	toastResults(
		() => form,
		() => null
	);
</script>

<div class="flex flex-col gap-6">
	<div class="flex items-center gap-3">
		<h1 class="text-2xl font-semibold">{m.admin_invitations()}</h1>
		{#if mayWrite}
			<Button href={resolve('/(admin)/admin/invitations/new')} class="ms-auto">{m.invitation_create()}</Button>
		{/if}
	</div>

	<Deferred value={data.listing}>
		{#snippet children({ invitations, nextPage })}
			{#if invitations.length === 0}
				<Empty.Root class="border border-dashed">
					<Empty.Header>
						<Empty.Media variant="icon"><IconMailPlus /></Empty.Media>
						<Empty.Title>{m.invitations_none()}</Empty.Title>
					</Empty.Header>
				</Empty.Root>
			{:else}
				<Table.Root>
					<Table.Header>
						<Table.Row>
							<Table.Head>{m.invitation_for()}</Table.Head>
							<Table.Head>{m.invitation_status()}</Table.Head>
							<Table.Head>{m.invitation_expiry()}</Table.Head>
							<Table.Head>{m.invitation_created_by()}</Table.Head>
							<Table.Head>{m.created_at()}</Table.Head>
							{#if mayWrite}<Table.Head><span class="sr-only">{m.actions()}</span></Table.Head>{/if}
						</Table.Row>
					</Table.Header>
					<Table.Body>
						{#each invitations as invitation (invitation.id)}
							<Table.Row>
								<Table.Cell>
									{#if invitation.member !== null}
										<a
											href={resolve('/(admin)/admin/members/[id]', { id: invitation.member.id })}
											class="font-medium underline-offset-4 hover:underline"
										>
											{invitation.member.name}
										</a>
									{:else if invitation.group !== null}
										<span class="flex flex-col">
											<a
												href={resolve('/(admin)/admin/groups/[id]', { id: invitation.group.id })}
												class="font-medium underline-offset-4 hover:underline"
											>
												{invitation.group.name}
											</a>
											<span class="text-xs text-muted-foreground">
												{invitation.maxUses === null
													? m.invitation_uses_unlimited({ count: invitation.useCount })
													: m.invitation_uses({ count: invitation.useCount, max: invitation.maxUses })}
											</span>
										</span>
									{/if}
									<Badge variant="outline">
										{invitation.kind === 'public' ? m.invitation_kind_link() : m.invitation_kind_person()}
									</Badge>
								</Table.Cell>
								<Table.Cell>
									{#if invitation.status !== null}
										<Badge variant={STATUS_VARIANTS[invitation.status]}>{STATUS_LABELS[invitation.status]()}</Badge>
									{/if}
								</Table.Cell>
								<Table.Cell class="text-muted-foreground">
									{invitation.expiresAt ? formatDate(invitation.expiresAt) : ''}
								</Table.Cell>
								<Table.Cell><SubjectName subject={invitation.createdBy} /></Table.Cell>
								<Table.Cell class="text-muted-foreground">
									{invitation.createdAt ? formatDate(invitation.createdAt) : ''}
								</Table.Cell>
								{#if mayWrite}
									<Table.Cell>
										{#if invitation.status === 'pending'}
											<ConfirmForm
												action="?/revoke"
												label={m.invitation_revoke()}
												title={m.invitation_revoke_title()}
												description={invitation.kind === 'public'
													? m.invitation_revoke_public_description()
													: m.invitation_revoke_individual_description()}
												fields={{ invitation_id: invitation.id }}
											/>
										{/if}
									</Table.Cell>
								{/if}
							</Table.Row>
						{/each}
					</Table.Body>
				</Table.Root>
			{/if}
			<Pager next={nextPage} />
		{/snippet}
	</Deferred>
</div>
