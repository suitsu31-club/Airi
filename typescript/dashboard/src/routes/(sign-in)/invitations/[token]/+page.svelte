<script lang="ts">
	import { enhance } from '$app/forms';
	import { page } from '$app/state';
	import FormAlert from '#lib/components/form-alert.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import { getLocale } from '#lib/paraglide/runtime.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const expires = $derived(
		data.expiresAt === null
			? null
			: new Date(data.expiresAt).toLocaleString(getLocale(), { dateStyle: 'medium', timeStyle: 'short' })
	);
</script>

<Card.Root>
	<Card.Header>
		<Card.Title><h1>{m.invitation_title({ site: page.data.site.name })}</h1></Card.Title>
		<Card.Description>
			{data.inviterName === null ? m.invitation_by_someone() : m.invitation_by({ name: data.inviterName })}
		</Card.Description>
	</Card.Header>
	<Card.Content class="flex flex-col gap-4">
		{#if data.public && data.groupName !== null}
			<p>{m.invitation_group({ group: data.groupName })}</p>
		{/if}
		{#if data.username !== null}
			<p>{m.invitation_username({ username: data.username })}</p>
		{/if}
		{#if expires !== null}
			<p class="text-sm text-muted-foreground">{m.invitation_expires({ date: expires })}</p>
		{/if}
		{#if data.signedInAs !== null}
			<Alert.Root>
				<Alert.Description>{m.invitation_signed_in_as({ name: data.signedInAs })}</Alert.Description>
			</Alert.Root>
		{/if}
		<FormAlert {form} />
	</Card.Content>
	<Card.Footer>
		<form method="POST" action="?/accept" use:enhance class="w-full">
			<Button type="submit" class="w-full">{m.invitation_accept()}</Button>
		</form>
	</Card.Footer>
</Card.Root>
