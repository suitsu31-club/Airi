<script lang="ts">
	import { resolve } from '$app/paths';
	import { IconSearch, IconUsers } from '@tabler/icons-svelte';
	import { formatDate } from '#lib/admin.js';
	import Deferred from '#lib/components/deferred.svelte';
	import MemberStateBadge from '#lib/components/member-state-badge.svelte';
	import Pager from '#lib/components/pager.svelte';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import * as NativeSelect from '#lib/components/ui/native-select/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<div class="flex flex-col gap-6">
	<h1 class="text-2xl font-semibold">{m.admin_members()}</h1>

	<form method="GET" class="flex flex-wrap items-end gap-3">
		<Field.Field class="w-64">
			<Field.FieldLabel for="q">{m.members_search()}</Field.FieldLabel>
			<Input id="q" name="q" type="search" value={data.query} placeholder={m.members_search_hint()} />
		</Field.Field>
		<Field.Field class="w-48">
			<Field.FieldLabel for="state">{m.members_state()}</Field.FieldLabel>
			<NativeSelect.Root id="state" name="state" value={data.state ?? ''}>
				<NativeSelect.Option value="">{m.members_state_any()}</NativeSelect.Option>
				<NativeSelect.Option value="invited">{m.member_state_invited()}</NativeSelect.Option>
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
		{#snippet children({ members, nextPage })}
			{#if members.length === 0}
				<Empty.Root class="border border-dashed">
					<Empty.Header>
						<Empty.Media variant="icon"><IconUsers /></Empty.Media>
						<Empty.Title>{m.members_none()}</Empty.Title>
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
						{#each members as member (member.id)}
							<Table.Row>
								<Table.Cell>
									<a
										href={resolve('/(admin)/admin/members/[id]', { id: member.id })}
										class="font-medium underline-offset-4 hover:underline"
									>
										{member.name}
									</a>
								</Table.Cell>
								<Table.Cell class="text-muted-foreground">{member.username ?? ''}</Table.Cell>
								<Table.Cell><MemberStateBadge state={member.state} /></Table.Cell>
								<Table.Cell class="text-muted-foreground">
									{member.createdAt ? formatDate(member.createdAt) : ''}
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
