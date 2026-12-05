<script lang="ts">
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import { upstreamMessage } from '#lib/upstream.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<Card.Root>
	<Card.Header>
		<Card.Title><h1>{m.upstream_title()}</h1></Card.Title>
		<Card.Description>{upstreamMessage(data.outcome)}</Card.Description>
	</Card.Header>
	<Card.Footer class="flex gap-3">
		{#if data.enrolling}
			<Button href="/enrol">{m.upstream_back_to_enrol()}</Button>
		{/if}
		<Button href="/sign-in" variant="outline">{m.sign_in_back()}</Button>
	</Card.Footer>
</Card.Root>
