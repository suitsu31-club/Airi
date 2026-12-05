<script lang="ts">
	import { enhance } from '$app/forms';
	import type { Snippet } from 'svelte';
	import FormAlert from '#lib/components/form-alert.svelte';
	import { Button, type ButtonSize, type ButtonVariant } from '#lib/components/ui/button/index.js';
	import * as Dialog from '#lib/components/ui/dialog/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { formAction } from '#lib/form-action.js';

	/**
	 * A button that opens a form in a dialog, posted with the hidden `fields`
	 * to `action`: `?/name` for this page's action (the page keeps its
	 * query), or another page's URL. A refused form stays open with its
	 * error; anything else closes it and updates the page, whose `form` then
	 * holds the action's result.
	 */
	let {
		action,
		label,
		title,
		description,
		submit,
		fields = {},
		variant = 'outline',
		size = 'sm',
		children
	}: {
		action: string;
		label: string;
		title: string;
		description?: string | undefined;
		submit: string;
		fields?: Record<string, string>;
		variant?: ButtonVariant;
		size?: ButtonSize;
		children: Snippet;
	} = $props();

	let open = $state(false);
	let failure = $state<Record<string, unknown> | null>(null);
</script>

<Dialog.Root bind:open onOpenChange={() => (failure = null)}>
	<Dialog.Trigger>
		{#snippet child({ props })}
			<Button {...props} {variant} {size}>{label}</Button>
		{/snippet}
	</Dialog.Trigger>
	<Dialog.Content>
		<form
			method="POST"
			action={action.startsWith('?/') ? formAction(action.slice(2)) : action}
			class="flex flex-col gap-6"
			use:enhance={() =>
				async ({ result, update }) => {
					if (result.type === 'failure') {
						failure = result.data ?? null;
						return;
					}
					open = false;
					await update();
				}}
		>
			<Dialog.Header>
				<Dialog.Title>{title}</Dialog.Title>
				{#if description}
					<Dialog.Description>{description}</Dialog.Description>
				{/if}
			</Dialog.Header>
			<FormAlert form={failure} />
			{#each Object.entries(fields) as [name, value] (name)}
				<input type="hidden" {name} {value} />
			{/each}
			<Field.FieldGroup>
				{@render children()}
			</Field.FieldGroup>
			<Dialog.Footer>
				<Button type="submit">{submit}</Button>
			</Dialog.Footer>
		</form>
	</Dialog.Content>
</Dialog.Root>
