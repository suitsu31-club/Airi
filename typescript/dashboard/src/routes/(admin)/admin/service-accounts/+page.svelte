<script lang="ts">
	import { resolve } from '$app/paths';
	import { IconRobot, IconSearch } from '@tabler/icons-svelte';
	import { can } from '#lib/abilities.js';
	import { formatDate } from '#lib/admin.js';
	import Deferred from '#lib/components/deferred.svelte';
	import FormDialog from '#lib/components/form-dialog.svelte';
	import MemberStateBadge from '#lib/components/member-state-badge.svelte';
	import Pager from '#lib/components/pager.svelte';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import * as NativeSelect from '#lib/components/ui/native-select/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import { toastResults } from '#lib/toast.svelte.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	// A created account opens its page; only failures are left to show.
	toastResults(
		() => form,
		() => null
	);
</script>

<div class="flex flex-col gap-6">
	<div class="flex items-center gap-3">
		<h1 class="text-2xl font-semibold">{m.admin_service_accounts()}</h1>
		{#if can(data.abilities, 'membership.service_accounts.write')}
			<div class="ms-auto">
				<FormDialog
					action="?/create"
					label={m.service_accounts_create()}
					title={m.service_accounts_create()}
					description={m.service_accounts_create_description()}
					submit={m.service_accounts_create()}
					variant="default"
				>
					<Field.Field>
						<Field.FieldLabel for="create-username">{m.members_username()}</Field.FieldLabel>
						<Input
							id="create-username"
							name="username"
							autocomplete="off"
							autocapitalize="none"
							spellcheck="false"
							required
						/>
					</Field.Field>
					<Field.Field>
						<Field.FieldLabel for="create-display-name">{m.member_display_name()}</Field.FieldLabel>
						<Input id="create-display-name" name="display_name" autocomplete="off" required />
					</Field.Field>
				</FormDialog>
			</div>
		{/if}
	</div>

	<form method="GET" class="flex flex-wrap items-end gap-3">
		<Field.Field class="w-64">
			<Field.FieldLabel for="q">{m.members_search()}</Field.FieldLabel>
			<Input id="q" name="q" type="search" value={data.query} placeholder={m.members_search_hint()} />
		</Field.Field>
		<Field.Field class="w-48">
			<Field.FieldLabel for="state">{m.members_state()}</Field.FieldLabel>
			<NativeSelect.Root id="state" name="state" value={data.state ?? ''}>
				<NativeSelect.Option value="">{m.members_state_any()}</NativeSelect.Option>
				<NativeSelect.Option value="active">{m.member_state_active()}</NativeSelect.Option>
				<NativeSelect.Option value="suspended">{m.member_state_suspended()}</NativeSelect.Option>
				<NativeSelect.Option value="deleted">{m.member_state_deleted()}</NativeSelect.Option>
			</NativeSelect.Root>
		</Field.Field>
		<Button type="submit" variant="outline">
			<IconSearch data-icon="inline-start" />
			{m.members_search_submit()}
		</Button>
	</form>

	<Deferred value={data.listing}>
		{#snippet children({ accounts, nextPage })}
			{#if accounts.length === 0}
				<Empty.Root class="border border-dashed">
					<Empty.Header>
						<Empty.Media variant="icon"><IconRobot /></Empty.Media>
						<Empty.Title>{m.service_accounts_none()}</Empty.Title>
					</Empty.Header>
				</Empty.Root>
			{:else}
				<Table.Root>
					<Table.Header>
						<Table.Row>
							<Table.Head>{m.members_name()}</Table.Head>
							<Table.Head>{m.members_username()}</Table.Head>
							<Table.Head>{m.members_state()}</Table.Head>
							<Table.Head>{m.created_at()}</Table.Head>
						</Table.Row>
					</Table.Header>
					<Table.Body>
						{#each accounts as account (account.id)}
							<Table.Row>
								<Table.Cell>
									<a
										href={resolve('/(admin)/admin/service-accounts/[id]', { id: account.id })}
										class="font-medium underline-offset-4 hover:underline"
									>
										{account.name}
									</a>
								</Table.Cell>
								<Table.Cell class="text-muted-foreground">{account.username}</Table.Cell>
								<Table.Cell><MemberStateBadge state={account.state} /></Table.Cell>
								<Table.Cell class="text-muted-foreground">
									{account.createdAt ? formatDate(account.createdAt) : ''}
								</Table.Cell>
							</Table.Row>
						{/each}
					</Table.Body>
				</Table.Root>
			{/if}
			<Pager next={nextPage} />
		{/snippet}
	</Deferred>
</div>
