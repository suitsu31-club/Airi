<script lang="ts">
	import { IconChevronRight } from '@tabler/icons-svelte';
	import type { Snippet } from 'svelte';
	import type { TreeGroup } from '#lib/admin.js';
	import GroupTreeLevel from '#lib/components/group-tree-level.svelte';
	import { Button } from '#lib/components/ui/button/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import { cn } from '#lib/utils.js';

	/** A group of a tree, which opens to the groups under it. */
	let {
		group,
		item,
		exclude
	}: { group: TreeGroup; item: Snippet<[TreeGroup]>; exclude?: string | undefined } = $props();

	let open = $state(false);
</script>

<li>
	<div class="flex items-center gap-1">
		<Button
			variant="ghost"
			size="icon-sm"
			aria-expanded={open}
			aria-label={open ? m.groups_tree_collapse({ group: group.name }) : m.groups_tree_expand({ group: group.name })}
			onclick={() => (open = !open)}
		>
			<IconChevronRight class={cn('transition-transform', open && 'rotate-90')} />
		</Button>
		{@render item(group)}
	</div>
	{#if open}
		<ul class="ms-4 border-s ps-2">
			<GroupTreeLevel parentId={group.id} {item} {exclude} />
		</ul>
	{/if}
</li>
