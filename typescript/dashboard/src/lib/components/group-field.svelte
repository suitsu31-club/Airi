<script lang="ts">
	import type { TreeGroup } from '#lib/admin.js';
	import GroupPicker from '#lib/components/group-picker.svelte';
	import * as Field from '#lib/components/ui/field/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import { cn } from '#lib/utils.js';

	/**
	 * A form field that holds a group picked from the tree, as the hidden
	 * input `name` (empty for the top level, or before a pick).
	 */
	let {
		name,
		label,
		group = null,
		allowTop = false,
		exclude
	}: {
		name: string;
		label: string;
		group?: TreeGroup | null;
		allowTop?: boolean;
		exclude?: string | undefined;
	} = $props();

	let picked = $state<{ group: TreeGroup | null } | null>(null);
	const current = $derived(picked === null ? group : picked.group);
</script>

<Field.Field>
	<Field.FieldLabel>{label}</Field.FieldLabel>
	<div class="flex items-center gap-3">
		<span class={cn('text-sm', current === null && 'text-muted-foreground')}>
			{current === null ? (allowTop ? m.group_picker_top() : m.group_picker_none()) : current.name}
		</span>
		<GroupPicker label={m.group_picker_choose()} {allowTop} {exclude} onselect={(chosen) => (picked = { group: chosen })} />
	</div>
	<input type="hidden" {name} value={current?.id ?? ''} />
</Field.Field>
