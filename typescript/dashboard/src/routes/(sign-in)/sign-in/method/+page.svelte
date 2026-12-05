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

	/** One section per method, in the configured order; a mailed code and a link share one. */
	const sections = $derived([
		...new Set(data.methods.map((method) => (method === 'magic_link' ? 'email_code' : method)))
	]);
	const codeSent = $derived(form !== null && form !== undefined && 'codeSent' in form);
</script>

<Card.Root>
	<Card.Header>
		<Card.Title><h1>{m.method_title()}</h1></Card.Title>
	</Card.Header>
	<Card.Content class="flex flex-col gap-6" onsubmitcapture={() => (clientError = null)}>
		<FormAlert form={clientError ?? form} />
		{#each sections as section, index (section)}
			{#if index > 0}
				<Field.FieldSeparator>{m.sign_in_or()}</Field.FieldSeparator>
			{/if}
			{#if section === 'password'}
				<form method="POST" action="?/password" use:enhance>
					<Field.FieldGroup>
						<Field.Field>
							<Field.FieldLabel for="password">{m.method_password()}</Field.FieldLabel>
							<!-- svelte-ignore a11y_autofocus -->
							<Input
								id="password"
								name="password"
								type="password"
								autocomplete="current-password"
								required
								autofocus={index === 0}
							/>
						</Field.Field>
						<Button type="submit">{m.sign_in_continue()}</Button>
					</Field.FieldGroup>
				</form>
			{:else if section === 'passkey'}
				<PasskeyButton mode="sign-in" label={m.passkey_sign_in()} onerror={(e) => (clientError = e)} />
			{:else if section === 'email_code'}
				{#if codeSent}
					{#if data.methods.includes('email_code')}
						<form method="POST" action="?/emailCode" use:enhance>
							<Field.FieldGroup>
								<Field.Field>
									<Field.FieldLabel for="code">{m.method_email_code()}</Field.FieldLabel>
									<!-- svelte-ignore a11y_autofocus -->
									<Input
										id="code"
										name="code"
										inputmode="numeric"
										autocomplete="one-time-code"
										required
										autofocus
									/>
									<Field.FieldDescription>{m.method_code_sent()}</Field.FieldDescription>
								</Field.Field>
								<Button type="submit">{m.sign_in_continue()}</Button>
							</Field.FieldGroup>
						</form>
					{/if}
					{#if data.methods.includes('magic_link')}
						<p class="text-sm text-muted-foreground">{m.method_link_sent()}</p>
					{/if}
				{/if}
				<form method="POST" action="?/requestCode" use:enhance>
					<Button type="submit" variant="outline" class="w-full">
						{codeSent ? m.method_email_again() : m.method_email_me()}
					</Button>
				</form>
			{:else if section === 'upstream'}
				<UpstreamButtons providers={data.providers} />
			{/if}
		{/each}
	</Card.Content>
	<Card.Footer>
		<Button href="/sign-in" variant="link">{m.sign_in_start_over()}</Button>
	</Card.Footer>
</Card.Root>
