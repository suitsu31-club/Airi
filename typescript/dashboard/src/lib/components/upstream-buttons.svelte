<script lang="ts">
	import { Button } from '#lib/components/ui/button/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/**
	 * One button per upstream provider, posting the page's `upstream` action
	 * with the chosen `provider` (and `return_to`, for a page that begins the
	 * flow). The action redirects to the provider, so the form isn't enhanced.
	 */
	let { providers, returnTo }: { providers: { id: string; displayName: string }[]; returnTo?: string } =
		$props();
</script>

{#if providers.length > 0}
	<form method="POST" action="?/upstream" class="flex flex-col gap-3">
		{#if returnTo !== undefined}
			<input type="hidden" name="return_to" value={returnTo} />
		{/if}
		{#each providers as provider (provider.id)}
			<Button type="submit" variant="outline" name="provider" value={provider.id}>
				{m.upstream_continue_with({ provider: provider.displayName })}
			</Button>
		{/each}
	</form>
{/if}
