<script lang="ts">
	import { enhance } from '$app/forms';
	import { IconClipboardList, IconKey, IconUserPlus, IconUsersGroup } from '@tabler/icons-svelte';
	import { formatDate } from '#lib/admin.js';
	import Deferred from '#lib/components/deferred.svelte';
	import { Badge, type BadgeVariant } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Item from '#lib/components/ui/item/index.js';
	import { Skeleton } from '#lib/components/ui/skeleton/index.js';
	import WindowText from '#lib/components/window-text.svelte';
	import { m } from '#lib/paraglide/messages.js';
	import { toastResults } from '#lib/toast.svelte.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	toastResults(
		() => form,
		(result) => (result.requested ? m.groups_requested({ group: result.requested }) : null)
	);

	const STATE_LABELS = {
		pending: m.join_request_state_pending,
		approved: m.join_request_state_approved,
		rejected: m.join_request_state_rejected,
		expired: m.join_request_state_expired
	};
	const STATE_VARIANTS: Record<keyof typeof STATE_LABELS, BadgeVariant> = {
		pending: 'secondary',
		approved: 'default',
		rejected: 'destructive',
		expired: 'outline'
	};
</script>

{#snippet rows(count: number)}
	<div class="flex flex-col gap-2.5">
		{#each { length: count }, row (row)}
			<Skeleton class="h-16 w-full" />
		{/each}
	</div>
{/snippet}

<div class="flex flex-col gap-8">
	<h1 class="text-2xl font-semibold">{m.groups_title()}</h1>

	<section class="flex flex-col gap-4">
		<h2 class="text-xl font-semibold">{m.groups_your_groups()}</h2>
		<Deferred value={data.memberships}>
			{#snippet skeleton()}{@render rows(2)}{/snippet}
			{#snippet children(memberships)}
				{#if memberships.length === 0}
					<Empty.Root class="border border-dashed">
						<Empty.Header>
							<Empty.Media variant="icon"><IconUsersGroup /></Empty.Media>
							<Empty.Title>{m.groups_no_memberships()}</Empty.Title>
						</Empty.Header>
					</Empty.Root>
				{:else}
					<Item.Group>
						{#each memberships as membership (membership.groupId)}
							<Item.Root variant="outline" size="sm">
								<Item.Media variant="icon"><IconUsersGroup /></Item.Media>
								<Item.Content>
									<Item.Title>{membership.groupName}</Item.Title>
									<Item.Description><WindowText window={membership.window} /></Item.Description>
								</Item.Content>
							</Item.Root>
						{/each}
					</Item.Group>
				{/if}
			{/snippet}
		</Deferred>
	</section>

	<section class="flex flex-col gap-4">
		<h2 class="text-xl font-semibold">{m.groups_your_roles()}</h2>
		<Deferred value={data.roles}>
			{#snippet skeleton()}{@render rows(2)}{/snippet}
			{#snippet children(roles)}
				{#if roles.length === 0}
					<Empty.Root class="border border-dashed">
						<Empty.Header>
							<Empty.Media variant="icon"><IconKey /></Empty.Media>
							<Empty.Title>{m.groups_no_roles()}</Empty.Title>
						</Empty.Header>
					</Empty.Root>
				{:else}
					<Item.Group>
						{#each roles as role (role.id)}
							<Item.Root variant="outline" size="sm">
								<Item.Media variant="icon"><IconKey /></Item.Media>
								<Item.Content>
									<Item.Title>{role.roleName}</Item.Title>
									<Item.Description>
										{#if role.where.kind === 'organization'}
											{m.groups_role_organization()}
										{:else if role.where.kind === 'through'}
											{m.groups_role_through({ group: role.where.group })}
										{:else}
											{m.groups_role_in({ group: role.where.group })}
										{/if}
									</Item.Description>
									<Item.Description><WindowText window={role.window} /></Item.Description>
								</Item.Content>
							</Item.Root>
						{/each}
					</Item.Group>
				{/if}
			{/snippet}
		</Deferred>
	</section>

	<section class="flex flex-col gap-4">
		<h2 class="text-xl font-semibold">{m.groups_joinable()}</h2>
		<Deferred value={data.joining}>
			{#snippet skeleton()}{@render rows(3)}{/snippet}
			{#snippet children({ groups, nextPage, requests })}
				{@const pending = new Set(
					requests.filter((request) => request.state === 'pending').map((request) => request.groupId)
				)}
				{#if groups.length === 0}
					<Empty.Root class="border border-dashed">
						<Empty.Header>
							<Empty.Media variant="icon"><IconUserPlus /></Empty.Media>
							<Empty.Title>{m.groups_none()}</Empty.Title>
						</Empty.Header>
					</Empty.Root>
				{:else}
					<Item.Group>
						{#each groups as group (group.id)}
							<Item.Root variant="outline" size="sm">
								<Item.Media variant="icon"><IconUsersGroup /></Item.Media>
								<Item.Content>
									<Item.Title>{group.name}</Item.Title>
									{#if group.description}
										<Item.Description>{group.description}</Item.Description>
									{/if}
								</Item.Content>
								<Item.Actions>
									<form method="POST" action="?/request" use:enhance>
										<input type="hidden" name="group_id" value={group.id} />
										<Button type="submit" variant="outline" size="sm" disabled={pending.has(group.id)}>
											{pending.has(group.id) ? m.groups_pending() : m.groups_request()}
										</Button>
									</form>
								</Item.Actions>
							</Item.Root>
						{/each}
					</Item.Group>
				{/if}
				{#if nextPage !== null}
					<Button href={`?page=${encodeURIComponent(nextPage)}`} variant="link" class="self-start">
						{m.groups_next_page()}
					</Button>
				{/if}
			{/snippet}
		</Deferred>
	</section>

	<section class="flex flex-col gap-4">
		<h2 class="text-xl font-semibold">{m.groups_your_requests()}</h2>
		<Deferred value={data.joining}>
			{#snippet skeleton()}{@render rows(2)}{/snippet}
			{#snippet children({ requests })}
				{#if requests.length === 0}
					<Empty.Root class="border border-dashed">
						<Empty.Header>
							<Empty.Media variant="icon"><IconClipboardList /></Empty.Media>
							<Empty.Title>{m.groups_no_requests()}</Empty.Title>
						</Empty.Header>
					</Empty.Root>
				{:else}
					<Item.Group>
						{#each requests as request (request.id)}
							<Item.Root variant="outline" size="sm">
								<Item.Media variant="icon"><IconClipboardList /></Item.Media>
								<Item.Content>
									<Item.Title>{request.groupName}</Item.Title>
									{#if request.createdAt !== null}
										<Item.Description>{formatDate(request.createdAt)}</Item.Description>
									{/if}
								</Item.Content>
								<Item.Actions>
									<Badge variant={STATE_VARIANTS[request.state]}>{STATE_LABELS[request.state]()}</Badge>
								</Item.Actions>
							</Item.Root>
						{/each}
					</Item.Group>
				{/if}
			{/snippet}
		</Deferred>
	</section>
</div>
