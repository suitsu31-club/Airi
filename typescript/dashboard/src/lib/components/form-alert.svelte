<script lang="ts">
	import { IconAlertCircle } from '@tabler/icons-svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { formErrorMessage, type FormError } from '#lib/form-error.js';

	/**
	 * The error a form action failed with, if any. `form` is a page's `form`:
	 * whatever its actions return, of which failures are a {@link FormError}.
	 */
	let { form }: { form: object | null | undefined } = $props();
	const failure = $derived(form && 'error' in form ? (form as FormError) : null);
</script>

{#if failure}
	<Alert.Root variant="destructive">
		<IconAlertCircle />
		<Alert.Description>{formErrorMessage(failure)}</Alert.Description>
	</Alert.Root>
{/if}
