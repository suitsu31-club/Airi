<script lang="ts">
	import AppShell from '#lib/components/app-shell.svelte';
	import type { LayoutProps } from './$types';

	let { data, children }: LayoutProps = $props();
</script>

<AppShell memberName={data.memberName}>
	{@render children()}
</AppShell>
