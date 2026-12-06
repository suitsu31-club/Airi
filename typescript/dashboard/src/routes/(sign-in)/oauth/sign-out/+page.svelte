<script lang="ts">
	import { page } from '$app/state';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { m } from '#lib/paraglide/messages.js';

	let { data } = $props();
</script>

<Card.Root>
	<Card.Header>
		<!-- An administrator-given URL on another origin. -->
		{#if data.iconUrl !== null}
			<img src={data.iconUrl} alt="" class="size-12 rounded-md" referrerpolicy="no-referrer" />
		{/if}
		<Card.Title><h1>{m.oauth_sign_out_title({ site: page.data.site.name })}</h1></Card.Title>
		<Card.Description>
			{data.applicationName === null
				? m.oauth_sign_out_description_unknown()
				: m.oauth_sign_out_description({ application: data.applicationName })}
		</Card.Description>
	</Card.Header>
	<!-- No `use:enhance`: the answer may be a redirect to the application's origin. -->
	<Card.Footer class="flex flex-col gap-2">
		<form method="POST" action="?/confirm" class="w-full">
			<input type="hidden" name="request" value={data.request} />
			<Button type="submit" class="w-full">{m.oauth_sign_out_confirm()}</Button>
		</form>
		<form method="POST" action="?/decline" class="w-full">
			<input type="hidden" name="request" value={data.request} />
			<Button type="submit" variant="outline" class="w-full">{m.oauth_sign_out_decline()}</Button>
		</form>
	</Card.Footer>
</Card.Root>
