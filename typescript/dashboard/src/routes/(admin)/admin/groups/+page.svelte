<script lang="ts">
	import { resolve } from '$app/paths';
	import { IconHierarchy2 } from '@tabler/icons-svelte';
	import { can } from '#lib/abilities.js';
	import Deferred from '#lib/components/deferred.svelte';
	import FormDialog from '#lib/components/form-dialog.svelte';
	import GroupFormFields from '#lib/components/group-form-fields.svelte';
	import GroupTreeNode from '#lib/components/group-tree-node.svelte';
	import Pager from '#lib/components/pager.svelte';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<div class="flex flex-col gap-6">
	<div class="flex items-center gap-3">
		<h1 class="text-2xl font-semibold">{m.admin_groups()}</h1>
		{#if can(data.abilities, 'membership.groups.write')}
			<div class="ms-auto">
				<FormDialog
					action="?/create"
					label={m.group_create()}
					title={m.group_create()}
					description={m.group_create_top_description()}
					submit={m.group_create()}
					variant="default"
				>
					<GroupFormFields id="create" />
				</FormDialog>
			</div>
		{/if}
	</div>

	<Deferred value={data.roots}>
		{#snippet children(roots)}
			{#if roots.groups.length === 0}
				<Empty.Root class="border border-dashed">
					<Empty.Header>
						<Empty.Media variant="icon"><IconHierarchy2 /></Empty.Media>
						<Empty.Title>{m.groups_admin_none()}</Empty.Title>
					</Empty.Header>
				</Empty.Root>
			{:else}
				<ul>
					{#each roots.groups as group (group.id)}
						<GroupTreeNode {group}>
							{#snippet item(group)}
								<a
									href={resolve('/(admin)/admin/groups/[id]', { id: group.id })}
									class="font-medium underline-offset-4 hover:underline"
								>
									{group.name}
								</a>
								<span class="text-sm text-muted-foreground">{group.slug}</span>
							{/snippet}
						</GroupTreeNode>
					{/each}
				</ul>
			{/if}
			<Pager next={roots.next} />
		{/snippet}
	</Deferred>
</div>
