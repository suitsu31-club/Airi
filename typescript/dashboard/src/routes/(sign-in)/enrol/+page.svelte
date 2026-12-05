<script lang="ts">
	import { enhance } from '$app/forms';
	import FormAlert from '#lib/components/form-alert.svelte';
	import PasskeyButton from '#lib/components/passkey-button.svelte';
	import UpstreamButtons from '#lib/components/upstream-buttons.svelte';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import type { FormError } from '#lib/form-error.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let clientError = $state<FormError | null>(null);
</script>

<Card.Root>
	<Card.Header>
		<Card.Title><h1>{m.enrol_title()}</h1></Card.Title>
		<Card.Description>{m.enrol_description()}</Card.Description>
	</Card.Header>
	<Card.Content class="flex flex-col gap-6" onsubmitcapture={() => (clientError = null)}>
		<FormAlert form={clientError ?? form} />

		<form method="POST" action="?/names" use:enhance={() => ({ update }) => update({ reset: false })}>
			<Field.FieldGroup>
				<Field.Field>
					<Field.FieldLabel for="username">{m.enrol_username()}</Field.FieldLabel>
					{#if data.usernameFixed}
						<p id="username" class="font-medium">{data.username}</p>
						<input type="hidden" name="username" value={data.username} />
						<Field.FieldDescription>{m.enrol_username_fixed()}</Field.FieldDescription>
					{:else}
						<!-- svelte-ignore a11y_autofocus -->
						<Input
							id="username"
							name="username"
							autocomplete="username"
							autocapitalize="none"
							spellcheck="false"
							value={data.username}
							required
							autofocus={data.methods.length === 0}
						/>
					{/if}
				</Field.Field>
				<Field.Field>
					<Field.FieldLabel for="display_name">{m.enrol_display_name()}</Field.FieldLabel>
					<Input id="display_name" name="display_name" autocomplete="name" value={data.displayName} />
					<Field.FieldDescription>{m.enrol_display_name_hint()}</Field.FieldDescription>
				</Field.Field>
				<Button type="submit" variant={data.methods.length === 0 ? 'default' : 'outline'}>
					{m.enrol_save()}
				</Button>
			</Field.FieldGroup>
		</form>

		{#if data.methods.length === 0}
			<p class="text-sm text-muted-foreground">{m.enrol_pick_username()}</p>
		{:else}
			<Field.FieldSeparator>{m.enrol_credential()}</Field.FieldSeparator>
			{#each data.methods as method (method)}
				{#if method === 'passkey'}
					<PasskeyButton mode="enrol" label={m.passkey_create()} onerror={(e) => (clientError = e)} />
				{:else if method === 'password'}
					<form method="POST" action="?/password" use:enhance>
						<Field.FieldGroup>
							<Field.Field>
								<Field.FieldLabel for="password">{m.enrol_password()}</Field.FieldLabel>
								<Input id="password" name="password" type="password" autocomplete="new-password" required />
							</Field.Field>
							<Field.Field>
								<Field.FieldLabel for="confirm">{m.enrol_password_confirm()}</Field.FieldLabel>
								<Input id="confirm" name="confirm" type="password" autocomplete="new-password" required />
							</Field.Field>
							<Button type="submit" variant="outline">{m.enrol_password_set()}</Button>
						</Field.FieldGroup>
					</form>
				{:else if method === 'upstream'}
					<UpstreamButtons providers={data.providers} />
				{/if}
			{/each}
		{/if}
	</Card.Content>
</Card.Root>
