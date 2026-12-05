<script lang="ts">
	import { enhance } from '$app/forms';
	import { Button, type ButtonSize, type ButtonVariant } from '#lib/components/ui/button/index.js';
	import * as AlertDialog from '#lib/components/ui/alert-dialog/index.js';
	import { formAction } from '#lib/form-action.js';
	import { m } from '#lib/paraglide/messages.js';

	/**
	 * A button that asks before it posts `fields` to `action`: `?/name` for
	 * this page's action (the page keeps its query), or another page's URL.
	 * The page's `form` then holds the action's result, or why it was
	 * refused.
	 */
	let {
		action,
		label,
		title,
		description,
		confirm = label,
		fields = {},
		variant = 'destructive',
		size = 'sm'
	}: {
		action: string;
		label: string;
		title: string;
		description: string;
		confirm?: string;
		fields?: Record<string, string>;
		variant?: ButtonVariant;
		size?: ButtonSize;
	} = $props();

	let open = $state(false);
</script>

<AlertDialog.Root bind:open>
	<AlertDialog.Trigger>
		{#snippet child({ props })}
			<Button {...props} {variant} {size}>{label}</Button>
		{/snippet}
	</AlertDialog.Trigger>
	<AlertDialog.Content>
		<form
			method="POST"
			action={action.startsWith('?/') ? formAction(action.slice(2)) : action}
			class="contents"
			use:enhance={() => {
				open = false;
				return ({ update }) => update();
			}}
		>
			{#each Object.entries(fields) as [name, value] (name)}
				<input type="hidden" {name} {value} />
			{/each}
			<AlertDialog.Header>
				<AlertDialog.Title>{title}</AlertDialog.Title>
				<AlertDialog.Description>{description}</AlertDialog.Description>
			</AlertDialog.Header>
			<AlertDialog.Footer>
				<AlertDialog.Cancel>{m.dialog_cancel()}</AlertDialog.Cancel>
				<Button type="submit" variant={variant === 'destructive' ? 'destructive' : 'default'}>{confirm}</Button>
			</AlertDialog.Footer>
		</form>
	</AlertDialog.Content>
</AlertDialog.Root>
