<script lang="ts">
	import { page } from '$app/state';
	import { IconAlertCircle } from '@tabler/icons-svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
</script>

<Alert.Root variant="destructive">
	<IconAlertCircle />
	<Alert.Title>{page.status}</Alert.Title>
	{#if page.error?.message}
		<Alert.Description>{page.error.message}</Alert.Description>
	{/if}
</Alert.Root>
