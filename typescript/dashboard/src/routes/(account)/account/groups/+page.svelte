<script lang="ts">
	import { enhance } from '$app/forms';
	import { formatDate } from '#lib/admin.js';
	import FormAlert from '#lib/components/form-alert.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Badge, type BadgeVariant } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import WindowText from '#lib/components/window-text.svelte';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const pending = $derived(
		new Set(data.requests.filter((request) => request.state === 'pending').map((request) => request.groupId))
	);
	const requested = $derived(form && 'requested' in form && form.requested ? form.requested : null);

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

<div class="flex flex-col gap-8">
	<h1 class="text-2xl font-semibold">{m.groups_title()}</h1>
	<FormAlert {form} />
	{#if requested !== null}
		<Alert.Root><Alert.Description>{m.groups_requested({ group: requested })}</Alert.Description></Alert.Root>
	{/if}

	<section class="flex flex-col gap-4">
		<h2 class="text-xl font-semibold">{m.groups_your_groups()}</h2>
		{#if data.memberships.length === 0}
			<p class="text-muted-foreground">{m.groups_no_memberships()}</p>
		{:else}
			<Table.Root>
				<Table.Header>
					<Table.Row>
						<Table.Head>{m.groups_group()}</Table.Head>
						<Table.Head>{m.window_legend()}</Table.Head>
					</Table.Row>
				</Table.Header>
				<Table.Body>
					{#each data.memberships as membership (membership.groupId)}
						<Table.Row>
							<Table.Cell class="font-medium">{membership.groupName}</Table.Cell>
							<Table.Cell><WindowText window={membership.window} /></Table.Cell>
						</Table.Row>
					{/each}
				</Table.Body>
			</Table.Root>
		{/if}
	</section>

	<section class="flex flex-col gap-4">
		<h2 class="text-xl font-semibold">{m.groups_your_roles()}</h2>
		{#if data.roles.length === 0}
			<p class="text-muted-foreground">{m.groups_no_roles()}</p>
		{:else}
			<Table.Root>
				<Table.Header>
					<Table.Row>
						<Table.Head>{m.groups_role()}</Table.Head>
						<Table.Head>{m.groups_role_where()}</Table.Head>
						<Table.Head>{m.window_legend()}</Table.Head>
					</Table.Row>
				</Table.Header>
				<Table.Body>
					{#each data.roles as role (role.id)}
						<Table.Row>
							<Table.Cell class="font-medium">{role.roleName}</Table.Cell>
							<Table.Cell class="text-muted-foreground">
								{#if role.where.kind === 'organization'}
									{m.groups_role_organization()}
								{:else if role.where.kind === 'through'}
									{m.groups_role_through({ group: role.where.group })}
								{:else}
									{m.groups_role_in({ group: role.where.group })}
								{/if}
							</Table.Cell>
							<Table.Cell><WindowText window={role.window} /></Table.Cell>
						</Table.Row>
					{/each}
				</Table.Body>
			</Table.Root>
		{/if}
	</section>

	<section class="flex flex-col gap-4">
		<h2 class="text-xl font-semibold">{m.groups_joinable()}</h2>
		{#if data.groups.length === 0}
			<p class="text-muted-foreground">{m.groups_none()}</p>
		{/if}
		<div class="grid gap-4 sm:grid-cols-2">
			{#each data.groups as group (group.id)}
				<Card.Root>
					<Card.Header>
						<Card.Title><h2>{group.name}</h2></Card.Title>
						{#if group.description}
							<Card.Description>{group.description}</Card.Description>
						{/if}
					</Card.Header>
					<Card.Footer>
						<form method="POST" action="?/request" use:enhance>
							<input type="hidden" name="group_id" value={group.id} />
							<Button type="submit" variant="outline" disabled={pending.has(group.id)}>
								{pending.has(group.id) ? m.groups_pending() : m.groups_request()}
							</Button>
						</form>
					</Card.Footer>
				</Card.Root>
			{/each}
		</div>
		{#if data.nextPage !== null}
			<Button href={`?page=${encodeURIComponent(data.nextPage)}`} variant="link">{m.groups_next_page()}</Button>
		{/if}
	</section>

	<section class="flex flex-col gap-4">
		<h2 class="text-xl font-semibold">{m.groups_your_requests()}</h2>
		{#if data.requests.length === 0}
			<p class="text-muted-foreground">{m.groups_no_requests()}</p>
		{:else}
			<ul class="flex flex-col gap-2">
				{#each data.requests as request (request.id)}
					<li class="flex items-center gap-3">
						<span class="font-medium">{request.groupName}</span>
						<Badge variant={STATE_VARIANTS[request.state]}>{STATE_LABELS[request.state]()}</Badge>
						{#if request.createdAt !== null}
							<span class="text-sm text-muted-foreground">{formatDate(request.createdAt)}</span>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
	</section>
</div>
