<script lang="ts">
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import type { Snippet } from 'svelte';

	/** The frame of a members-only page: the site, and who is signed in. */
	let { memberName, children }: { memberName: string; children: Snippet } = $props();
</script>

<div class="flex min-h-svh flex-col">
	<header class="flex items-center justify-between border-b px-6 py-3">
		<a href={resolve('/(account)/account')} class="font-semibold">{page.data.site.name}</a>
		<span class="text-sm text-muted-foreground">{memberName}</span>
	</header>
	<main class="mx-auto w-full max-w-5xl flex-1 px-6 py-8">
		{@render children()}
	</main>
</div>
