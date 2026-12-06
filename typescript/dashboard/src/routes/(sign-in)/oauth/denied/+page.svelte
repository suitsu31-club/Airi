<script lang="ts">
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { m } from '#lib/paraglide/messages.js';

	let { data } = $props();
</script>

<Card.Root>
	<Card.Header>
		<Card.Title><h1>{m.oauth_denied_title({ application: data.applicationName })}</h1></Card.Title>
		<Card.Description>{m.oauth_denied_description()}</Card.Description>
	</Card.Header>
	<!-- No `use:enhance`: going back is a redirect to the application's origin. -->
	<Card.Footer class="flex flex-col gap-2">
		<form method="POST" action="?/cancel" class="w-full">
			<input type="hidden" name="request" value={data.request} />
			<Button type="submit" class="w-full">{m.oauth_denied_back({ application: data.applicationName })}</Button>
		</form>
		<form method="POST" action="?/switch" class="w-full">
			<input type="hidden" name="request" value={data.request} />
			<Button type="submit" variant="outline" class="w-full">{m.oauth_denied_switch()}</Button>
		</form>
	</Card.Footer>
</Card.Root>
