<script lang="ts">
	import { IconCheck, IconCopy } from '@tabler/icons-svelte';
	import { Button } from '#lib/components/ui/button/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/** Copy `value` to the clipboard. */
	let { value }: { value: string } = $props();

	let copied = $state(false);

	async function copy() {
		await navigator.clipboard.writeText(value);
		copied = true;
	}
</script>

<Button variant="outline" onclick={copy}>
	{#if copied}
		<IconCheck data-icon="inline-start" />
		{m.copy_done()}
	{:else}
		<IconCopy data-icon="inline-start" />
		{m.copy()}
	{/if}
</Button>
