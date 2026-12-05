<script lang="ts">
	import { page } from '$app/state';
	import { Button } from '#lib/components/ui/button/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/**
	 * Keyset pagination of a list: back to the first page, or on to `next`,
	 * the list's `next_page_token`. The token is the URL's `param`; the
	 * page's other parameters (a search) stay.
	 */
	let { next, param = 'page' }: { next: string | null; param?: string } = $props();

	function href(token: string | null): string {
		const url = new URL(page.url.href);
		if (token === null) url.searchParams.delete(param);
		else url.searchParams.set(param, token);
		return url.pathname + url.search;
	}
</script>

{#if page.url.searchParams.has(param) || next !== null}
	<nav class="flex gap-2">
		{#if page.url.searchParams.has(param)}
			<Button href={href(null)} variant="outline" size="sm">{m.pager_first()}</Button>
		{/if}
		{#if next !== null}
			<Button href={href(next)} variant="outline" size="sm">{m.pager_next()}</Button>
		{/if}
	</nav>
{/if}
