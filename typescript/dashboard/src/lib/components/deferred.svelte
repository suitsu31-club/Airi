<script lang="ts" generics="T">
	import type { Snippet } from 'svelte';
	import { invalidateAll } from '$app/navigation';
	import { IconAlertCircle } from '@tabler/icons-svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import { Skeleton } from '#lib/components/ui/skeleton/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/**
	 * Part of a page that its load streams (an unawaited promise in the
	 * load's result): `skeleton` (by default `rows` bars) until `value`
	 * resolves, then `children` with it. Once shown, a reload keeps it until
	 * the new value is in. A rejected `value` shows why, with a retry.
	 */
	let {
		value,
		rows = 5,
		skeleton,
		children
	}: { value: Promise<T>; rows?: number; skeleton?: Snippet; children: Snippet<[T]> } = $props();

	/** The message of a streamed load's error (`App.Error`), when it has one. */
	function messageOf(error: unknown): string | null {
		return typeof error === 'object' && error !== null && 'message' in error && typeof error.message === 'string'
			? error.message
			: null;
	}
</script>

<svelte:boundary>
	{@render children(await value)}

	{#snippet pending()}
		{#if skeleton}
			{@render skeleton()}
		{:else}
			<div class="flex flex-col gap-3">
				{#each { length: rows }, row (row)}
					<Skeleton class="h-10 w-full" />
				{/each}
			</div>
		{/if}
	{/snippet}

	{#snippet failed(error, reset)}
		{@const message = messageOf(error)}
		<Alert.Root variant="destructive">
			<IconAlertCircle />
			<Alert.Title>{m.load_failed()}</Alert.Title>
			{#if message}
				<Alert.Description>{message}</Alert.Description>
			{/if}
			<Alert.Action>
				<Button variant="outline" size="sm" onclick={() => invalidateAll().then(reset)}>{m.load_retry()}</Button>
			</Alert.Action>
		</Alert.Root>
	{/snippet}
</svelte:boundary>
