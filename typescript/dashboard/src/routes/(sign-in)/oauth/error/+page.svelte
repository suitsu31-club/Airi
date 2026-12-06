<script lang="ts">
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { errorMessage } from '#lib/oauth.js';
	import { m } from '#lib/paraglide/messages.js';

	/** Why the request can't go back to its application, from the query: a known code picks the text. */
	const message = $derived(errorMessage(page.url.searchParams.get('error')));
</script>

<Card.Root>
	<Card.Header>
		<Card.Title><h1>{m.oauth_error_title()}</h1></Card.Title>
		<Card.Description>{message}</Card.Description>
	</Card.Header>
	<Card.Footer>
		<Button href={resolve('/(account)/account/apps')} class="w-full">{m.oauth_error_apps()}</Button>
	</Card.Footer>
</Card.Root>
