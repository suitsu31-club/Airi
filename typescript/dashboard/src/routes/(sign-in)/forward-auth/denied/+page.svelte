<script lang="ts">
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/** The protected host the member may not use, from the query: shown as text only. */
	const host = $derived(page.url.searchParams.get('host') ?? '');
</script>

<Card.Root>
	<Card.Header>
		<Card.Title>
			<h1>{host === '' ? m.forward_auth_denied_title_unknown() : m.forward_auth_denied_title({ host })}</h1>
		</Card.Title>
		<Card.Description>{m.forward_auth_denied_description()}</Card.Description>
	</Card.Header>
	<Card.Footer class="flex flex-col gap-2">
		<Button href={resolve('/(account)/account/apps')} class="w-full">{m.forward_auth_denied_apps()}</Button>
		<!-- Signing out ends on the sign-in page. -->
		<form method="POST" action={resolve('/sign-out')} class="w-full">
			<Button type="submit" variant="outline" class="w-full">{m.forward_auth_denied_switch()}</Button>
		</form>
	</Card.Footer>
</Card.Root>
