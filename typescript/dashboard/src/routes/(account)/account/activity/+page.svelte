<script lang="ts">
	import { IconHistory } from '@tabler/icons-svelte';
	import AuditTable from '#lib/components/audit-table.svelte';
	import Deferred from '#lib/components/deferred.svelte';
	import Pager from '#lib/components/pager.svelte';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<div class="flex flex-col gap-6">
	<div class="flex flex-col gap-1">
		<h1 class="text-2xl font-semibold">{m.activity_title()}</h1>
		<p class="text-sm text-muted-foreground">{m.activity_hint()}</p>
	</div>
	<Deferred value={data.listing}>
		{#snippet children({ records, nextPage })}
			{#if records.length === 0}
				<Empty.Root class="border border-dashed">
					<Empty.Header>
						<Empty.Media variant="icon"><IconHistory /></Empty.Media>
						<Empty.Title>{m.activity_none()}</Empty.Title>
					</Empty.Header>
				</Empty.Root>
			{:else}
				<AuditTable {records} showSubjects={false} />
			{/if}
			<Pager next={nextPage} />
		{/snippet}
	</Deferred>
</div>
