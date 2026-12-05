<script lang="ts">
	import { page } from '$app/state';
	import type { LayoutProps } from './$types';

	/** Pages for visitors who are not (yet) signed in: sign-in, consent, invitations. */
	let { children }: LayoutProps = $props();
</script>

<main class="mx-auto flex min-h-svh w-full max-w-sm flex-col justify-center gap-6 px-6 py-12">
	<p class="text-center text-xl font-semibold">{page.data.site.name}</p>
	{@render children()}
</main>
