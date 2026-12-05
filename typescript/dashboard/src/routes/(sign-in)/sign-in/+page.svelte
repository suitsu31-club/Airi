<script lang="ts">
	import { enhance } from '$app/forms';
	import FormAlert from '#lib/components/form-alert.svelte';
	import PasskeyButton from '#lib/components/passkey-button.svelte';
	import UpstreamButtons from '#lib/components/upstream-buttons.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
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
		<Card.Title><h1>{m.sign_in_title()}</h1></Card.Title>
	</Card.Header>
	<Card.Content class="flex flex-col gap-6" onsubmitcapture={() => (clientError = null)}>
		{#if data.expired}
			<Alert.Root><Alert.Description>{m.sign_in_expired()}</Alert.Description></Alert.Root>
		{/if}
		<FormAlert form={clientError ?? form} />

		<form method="POST" action="?/identify" use:enhance>
			<input type="hidden" name="return_to" value={data.returnTo} />
			<Field.FieldGroup>
				<Field.Field>
					<Field.FieldLabel for="identifier">{m.sign_in_identifier()}</Field.FieldLabel>
					<!-- svelte-ignore a11y_autofocus -->
					<Input
						id="identifier"
						name="identifier"
						autocomplete="username webauthn"
						autocapitalize="none"
						spellcheck="false"
						required
						autofocus
					/>
				</Field.Field>
				<Button type="submit">{m.sign_in_continue()}</Button>
			</Field.FieldGroup>
		</form>

		<Field.FieldSeparator>{m.sign_in_or()}</Field.FieldSeparator>

		<div class="flex flex-col gap-3">
			<PasskeyButton mode="sign-in" autofill label={m.passkey_sign_in()} onerror={(e) => (clientError = e)} />
			<UpstreamButtons providers={data.providers} returnTo={data.returnTo} />
		</div>
	</Card.Content>
</Card.Root>
