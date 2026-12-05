<script lang="ts">
	import { enhance } from '$app/forms';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import { toastResults } from '#lib/toast.svelte.js';
	import type { PageProps } from './$types';

	let { form }: PageProps = $props();

	// The outcome replaces the button below; only a failure needs a toast.
	toastResults(
		() => form,
		() => null
	);

	/** Set once verified: the address, when the page knows it. */
	const verified = $derived(form && 'verified' in form ? { address: form.verified ?? null } : null);
</script>

<Card.Root class="mx-auto max-w-md">
	<Card.Header>
		<Card.Title><h1>{m.verify_title()}</h1></Card.Title>
		<Card.Description>{m.verify_description()}</Card.Description>
	</Card.Header>
	<Card.Content class="flex flex-col gap-4">
		{#if verified !== null}
			<Alert.Root>
				<Alert.Description>
					{verified.address === null ? m.verify_done() : m.verify_done_address({ address: verified.address })}
				</Alert.Description>
			</Alert.Root>
		{:else}
			<form method="POST" action="?/verify" use:enhance>
				<Button type="submit" class="w-full">{m.verify_confirm()}</Button>
			</form>
		{/if}
	</Card.Content>
</Card.Root>
