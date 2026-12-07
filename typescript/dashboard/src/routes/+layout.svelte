<script lang="ts">
	import './layout.css';
	import { asset } from '$app/paths';
	import { onMount } from 'svelte';
	import { ModeWatcher } from 'mode-watcher';
	import { Toaster } from '#lib/components/ui/sonner/index.js';
	import type { LayoutProps } from './$types';

	let { data, children }: LayoutProps = $props();

	// Dialogs, pickers and passkey buttons work once the page is hydrated; a
	// browser test waits for this.
	onMount(() => {
		document.documentElement.dataset.hydrated = 'true';
	});
</script>

<svelte:head>
	<link rel="icon" type="image/svg+xml" href={asset('logo.svg')} />
	<title>{data.site.name}</title>
	<meta name="description" content={data.site.description} />
</svelte:head>

{@render children()}

<!-- app.html sets the mode before the first paint: its script carries the CSP nonce. -->
<ModeWatcher disableHeadScriptInjection />
<Toaster />
