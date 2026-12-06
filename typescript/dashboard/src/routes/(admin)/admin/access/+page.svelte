<script lang="ts">
	import { resolve } from '$app/paths';
	import { IconAppWindow } from '@tabler/icons-svelte';
	import Deferred from '#lib/components/deferred.svelte';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<div class="flex flex-col gap-6">
	<div class="flex flex-col gap-1">
		<h1 class="text-2xl font-semibold">{m.admin_access()}</h1>
		<p class="text-muted-foreground">{m.access_description()}</p>
	</div>

	<Deferred value={data.applications}>
		{#snippet children(applications)}
			{#if applications.length === 0}
				<Empty.Root class="border border-dashed">
					<Empty.Header>
						<Empty.Media variant="icon"><IconAppWindow /></Empty.Media>
						<Empty.Title>{m.access_none()}</Empty.Title>
					</Empty.Header>
				</Empty.Root>
			{:else}
				<Table.Root>
					<Table.Header>
						<Table.Row>
							<Table.Head>{m.access_application()}</Table.Head>
							<Table.Head>{m.access_launch_url()}</Table.Head>
						</Table.Row>
					</Table.Header>
					<Table.Body>
						{#each applications as application (application.id)}
							<Table.Row>
								<Table.Cell>
									<a
										href={resolve('/(admin)/admin/access/[id]', { id: application.id })}
										class="font-medium underline-offset-4 hover:underline"
									>
										{application.name}
									</a>
								</Table.Cell>
								<Table.Cell class="text-muted-foreground">{application.launchUrl ?? ''}</Table.Cell>
							</Table.Row>
						{/each}
					</Table.Body>
				</Table.Root>
			{/if}
		{/snippet}
	</Deferred>
</div>
