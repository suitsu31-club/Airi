<script lang="ts">
	import { page } from '$app/state';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { m } from '#lib/paraglide/messages.js';
</script>

<Card.Root>
	<Card.Header>
		<Card.Title>{page.status}</Card.Title>
		<Card.Description>{page.error?.message}</Card.Description>
	</Card.Header>
	<Card.Footer>
		<Button href="/sign-in" variant="outline">{m.sign_in_back()}</Button>
	</Card.Footer>
</Card.Root>
