<script lang="ts">
	import type { TreeGroup } from '#lib/admin.js';
	import GroupTreeLevel from '#lib/components/group-tree-level.svelte';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Dialog from '#lib/components/ui/dialog/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/**
	 * A button that opens the tree of groups to pick one from. `onselect`
	 * gets the group, or `null` for "the top level" when `allowTop`; the
	 * group `exclude` and everything under it can't be picked.
	 */
	let {
		label,
		allowTop = false,
		exclude,
		onselect
	}: {
		label: string;
		allowTop?: boolean;
		exclude?: string | undefined;
		onselect: (group: TreeGroup | null) => void;
	} = $props();

	let open = $state(false);

	function pick(group: TreeGroup | null) {
		onselect(group);
		open = false;
	}
</script>

<Dialog.Root bind:open>
	<Dialog.Trigger>
		{#snippet child({ props })}
			<Button {...props} variant="outline" size="sm">{label}</Button>
		{/snippet}
	</Dialog.Trigger>
	<Dialog.Content class="sm:max-w-lg">
		<Dialog.Header>
			<Dialog.Title>{m.group_picker_title()}</Dialog.Title>
		</Dialog.Header>
		{#if allowTop}
			<Button variant="outline" onclick={() => pick(null)}>{m.group_picker_top()}</Button>
		{/if}
		{#if open}
			<ul class="max-h-96 overflow-y-auto">
				<GroupTreeLevel parentId={null} {exclude}>
					{#snippet item(group)}
						<Button variant="ghost" size="sm" onclick={() => pick(group)}>{group.name}</Button>
					{/snippet}
				</GroupTreeLevel>
			</ul>
		{/if}
	</Dialog.Content>
</Dialog.Root>
