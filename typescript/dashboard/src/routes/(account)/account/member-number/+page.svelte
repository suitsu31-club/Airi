<script lang="ts">
	import { IconId } from '@tabler/icons-svelte';
	import { formatDate } from '#lib/admin.js';
	import Deferred from '#lib/components/deferred.svelte';
	import * as Card from '#lib/components/ui/card/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import { Skeleton } from '#lib/components/ui/skeleton/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<div class="flex flex-col gap-8">
	<h1 class="text-2xl font-semibold">{m.member_number_title()}</h1>

	<Deferred value={data.memberNumber}>
		{#snippet skeleton()}
			<Skeleton class="h-32 w-full" />
		{/snippet}
		{#snippet children(memberNumber)}
			{#if memberNumber === null}
				<Empty.Root class="border border-dashed">
					<Empty.Header>
						<Empty.Media variant="icon"><IconId /></Empty.Media>
						<Empty.Title>{m.member_number_none()}</Empty.Title>
					</Empty.Header>
				</Empty.Root>
			{:else}
				<Card.Root>
					<Card.Header>
						<Card.Title class="text-4xl tabular-nums">#{memberNumber.number}</Card.Title>
						{#if memberNumber.issuedAt}
							<Card.Description>
								{m.member_number_issued_on({ date: formatDate(memberNumber.issuedAt) })}
							</Card.Description>
						{/if}
					</Card.Header>
				</Card.Root>
			{/if}
		{/snippet}
	</Deferred>
</div>
