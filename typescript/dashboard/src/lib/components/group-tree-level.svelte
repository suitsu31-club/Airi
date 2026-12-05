<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { TreeGroup } from '#lib/admin.js';
	import GroupTreeLevel from '#lib/components/group-tree-level.svelte';
	import GroupTreeNode from '#lib/components/group-tree-node.svelte';
	import { Button } from '#lib/components/ui/button/index.js';
	import { Skeleton } from '#lib/components/ui/skeleton/index.js';
	import { groupChildren } from '#lib/groups.remote.js';
	import { m } from '#lib/paraglide/messages.js';

	/**
	 * The groups under `parentId` (the top of the tree for `null`), loaded a
	 * page at a time from `pageToken`. `item` renders a group's label; the
	 * group `exclude` and everything under it are left out.
	 */
	let {
		parentId,
		pageToken = '',
		item,
		exclude
	}: { parentId: string | null; pageToken?: string; item: Snippet<[TreeGroup]>; exclude?: string | undefined } =
		$props();

	let more = $state(false);
</script>

{#await groupChildren({ parentId, pageToken })}
	<li class="ps-8"><Skeleton class="h-6 w-40" /></li>
{:then level}
	{#if level.groups.length === 0 && pageToken === ''}
		<li class="py-1 ps-8 text-sm text-muted-foreground">{m.groups_tree_empty()}</li>
	{/if}
	{#each level.groups as group (group.id)}
		{#if group.id !== exclude}
			<GroupTreeNode {group} {item} {exclude} />
		{/if}
	{/each}
	{#if level.next !== null}
		{#if more}
			<GroupTreeLevel {parentId} pageToken={level.next} {item} {exclude} />
		{:else}
			<li class="ps-8">
				<Button variant="link" size="sm" onclick={() => (more = true)}>{m.groups_tree_more()}</Button>
			</li>
		{/if}
	{/if}
{:catch}
	<li class="py-1 ps-8 text-sm text-destructive">{m.groups_tree_failed()}</li>
{/await}
