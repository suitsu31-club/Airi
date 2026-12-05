<script lang="ts">
	import { resolve } from '$app/paths';
	import { can } from '#lib/abilities.js';
	import { formatDate } from '#lib/admin.js';
	import CopyButton from '#lib/components/copy-button.svelte';
	import ConfirmForm from '#lib/components/confirm-form.svelte';
	import FormAlert from '#lib/components/form-alert.svelte';
	import MemberStateBadge from '#lib/components/member-state-badge.svelte';
	import WindowText from '#lib/components/window-text.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const member = $derived(data.member);
	const mayWrite = $derived(can(data.abilities, 'membership.members.write'));
	const mayRevoke = $derived(can(data.abilities, 'auth.sessions.write'));
	const mayLink = $derived(can(data.abilities, 'auth.enrolment_links.write'));
	const issued = $derived(form && 'link' in form && form.link ? { link: form.link, expiresAt: form.expiresAt } : null);
</script>

<div class="flex flex-col gap-8">
	<div class="flex flex-wrap items-center gap-3">
		<h1 class="text-2xl font-semibold">{member.name}</h1>
		<MemberStateBadge state={member.state} />
		<div class="ms-auto flex gap-2">
			{#if mayWrite && member.state === 'active'}
				<ConfirmForm
					action="?/suspend"
					label={m.member_suspend()}
					title={m.member_suspend_title({ name: member.name })}
					description={m.member_suspend_description()}
				/>
			{:else if mayWrite && member.state === 'suspended'}
				<ConfirmForm
					action="?/reinstate"
					label={m.member_reinstate()}
					title={m.member_reinstate_title({ name: member.name })}
					description={m.member_reinstate_description()}
					variant="outline"
				/>
			{/if}
			{#if mayLink && member.state === 'invited'}
				<ConfirmForm
					action="?/enrolment_link"
					label={m.member_enrolment_link()}
					title={m.member_enrolment_link_title({ name: member.name })}
					description={m.member_enrolment_link_description()}
					variant="default"
				/>
			{/if}
			{#if mayRevoke}
				<ConfirmForm
					action="?/revoke_sessions"
					label={m.member_revoke_sessions()}
					title={m.member_revoke_sessions_title({ name: member.name })}
					description={m.member_revoke_sessions_description()}
				/>
			{/if}
		</div>
	</div>

	<FormAlert {form} />
	{#if form && 'revoked' in form && form.revoked !== undefined}
		<Alert.Root><Alert.Description>{m.member_sessions_revoked({ count: form.revoked })}</Alert.Description></Alert.Root>
	{/if}
	{#if issued !== null}
		<Alert.Root>
			<Alert.Title>{m.member_enrolment_link_issued()}</Alert.Title>
			<Alert.Description class="flex flex-col gap-3">
				{#if issued.expiresAt}
					<p>{m.member_enrolment_link_once({ date: formatDate(issued.expiresAt) })}</p>
				{/if}
				<div class="flex w-full gap-2">
					<Input value={issued.link} readonly aria-label={m.member_enrolment_link()} />
					<CopyButton value={issued.link} />
				</div>
			</Alert.Description>
		</Alert.Root>
	{/if}

	<Card.Root>
		<Card.Header>
			<Card.Title><h2>{m.member_profile()}</h2></Card.Title>
		</Card.Header>
		<Card.Content>
			<dl class="grid grid-cols-[max-content_1fr] gap-x-6 gap-y-2 text-sm">
				<dt class="text-muted-foreground">{m.members_username()}</dt>
				<dd>{member.username ?? '—'}</dd>
				<dt class="text-muted-foreground">{m.member_display_name()}</dt>
				<dd>{member.displayName ?? '—'}</dd>
				<dt class="text-muted-foreground">{m.created_at()}</dt>
				<dd>{member.createdAt ? formatDate(member.createdAt) : '—'}</dd>
				{#if member.deletedAt}
					<dt class="text-muted-foreground">{m.member_deleted_at()}</dt>
					<dd>{formatDate(member.deletedAt)}</dd>
				{/if}
				<dt class="text-muted-foreground">{m.member_contact_addresses()}</dt>
				<dd class="flex flex-col gap-1">
					{#each member.contactAddresses as address (address.id)}
						<span class="flex flex-wrap items-center gap-2">
							{address.address}
							{#if address.isPrimary}<Badge variant="secondary">{m.member_address_primary()}</Badge>{/if}
							{#if !address.verified}<Badge variant="outline">{m.member_address_unverified()}</Badge>{/if}
						</span>
					{:else}
						<span>—</span>
					{/each}
				</dd>
			</dl>
		</Card.Content>
	</Card.Root>

	{#if data.memberships !== null}
		<section class="flex flex-col gap-3">
			<h2 class="text-xl font-semibold">{m.member_groups()}</h2>
			{#if data.memberships.length === 0}
				<p class="text-muted-foreground">{m.member_groups_none()}</p>
			{:else}
				<Table.Root>
					<Table.Header>
						<Table.Row>
							<Table.Head>{m.grant_group()}</Table.Head>
							<Table.Head>{m.window_legend()}</Table.Head>
						</Table.Row>
					</Table.Header>
					<Table.Body>
						{#each data.memberships as membership (membership.groupId)}
							<Table.Row>
								<Table.Cell>
									<a
										href={resolve('/(admin)/admin/groups/[id]', { id: membership.groupId })}
										class="font-medium underline-offset-4 hover:underline"
									>
										{membership.groupName}
									</a>
								</Table.Cell>
								<Table.Cell><WindowText window={membership.window} /></Table.Cell>
							</Table.Row>
						{/each}
					</Table.Body>
				</Table.Root>
			{/if}
		</section>
	{/if}

	{#if data.organizationGrants !== null && data.groupGrants !== null}
		<section class="flex flex-col gap-3">
			<h2 class="text-xl font-semibold">{m.member_grants()}</h2>
			{#if data.organizationGrants.length === 0 && data.groupGrants.length === 0}
				<p class="text-muted-foreground">{m.member_grants_none()}</p>
			{:else}
				<Table.Root>
					<Table.Header>
						<Table.Row>
							<Table.Head>{m.grant_role()}</Table.Head>
							<Table.Head>{m.grant_scope()}</Table.Head>
							<Table.Head>{m.window_legend()}</Table.Head>
						</Table.Row>
					</Table.Header>
					<Table.Body>
						{#each data.organizationGrants as grant (grant.id)}
							<Table.Row>
								<Table.Cell>
									<a
										href={resolve('/(admin)/admin/roles/[id]', { id: grant.roleId })}
										class="font-medium underline-offset-4 hover:underline"
									>
										{grant.roleName}
									</a>
								</Table.Cell>
								<Table.Cell>{m.scope_organization()}</Table.Cell>
								<Table.Cell><WindowText window={grant.window} /></Table.Cell>
							</Table.Row>
						{/each}
						{#each data.groupGrants as grant (grant.id)}
							<Table.Row>
								<Table.Cell>
									<a
										href={resolve('/(admin)/admin/roles/[id]', { id: grant.roleId })}
										class="font-medium underline-offset-4 hover:underline"
									>
										{grant.roleName}
									</a>
								</Table.Cell>
								<Table.Cell>
									<a
										href={resolve('/(admin)/admin/groups/[id]/roles', { id: grant.groupId })}
										class="underline-offset-4 hover:underline"
									>
										{grant.groupName}
									</a>
								</Table.Cell>
								<Table.Cell><WindowText window={grant.window} /></Table.Cell>
							</Table.Row>
						{/each}
					</Table.Body>
				</Table.Root>
			{/if}
		</section>
	{/if}
</div>
