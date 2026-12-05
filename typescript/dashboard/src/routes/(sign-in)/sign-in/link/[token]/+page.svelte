<script lang="ts">
	import { enhance } from '$app/forms';
	import FormAlert from '#lib/components/form-alert.svelte';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const message = $derived(
		{
			confirm: '',
			expired: m.magic_link_expired(),
			rejected: m.magic_link_rejected(),
			wrong_browser: m.magic_link_wrong_browser()
		}[data.state]
	);
</script>

<Card.Root>
	<Card.Header>
		<Card.Title><h1>{m.magic_link_title()}</h1></Card.Title>
		{#if data.state === 'confirm'}
			<Card.Description>{m.magic_link_confirm({ username: data.username })}</Card.Description>
		{:else}
			<Card.Description>{message}</Card.Description>
		{/if}
	</Card.Header>
	<Card.Content class="flex flex-col gap-6">
		<FormAlert {form} />
		{#if data.state === 'confirm' && !form}
			<form method="POST" action="?/confirm" use:enhance>
				<Button type="submit" class="w-full">{m.magic_link_confirm_button()}</Button>
			</form>
		{/if}
	</Card.Content>
	<Card.Footer>
		<Button href="/sign-in" variant="link">{m.sign_in_back()}</Button>
	</Card.Footer>
</Card.Root>
