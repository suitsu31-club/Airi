<script lang="ts">
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { scopeLabel } from '#lib/oauth.js';
	import { m } from '#lib/paraglide/messages.js';

	let { data } = $props();
</script>

<Card.Root>
	<Card.Header>
		<!-- An administrator-given URL on another origin. -->
		{#if data.iconUrl !== null}
			<img src={data.iconUrl} alt="" class="size-12 rounded-md" referrerpolicy="no-referrer" />
		{/if}
		<Card.Title><h1>{m.oauth_consent_title({ application: data.applicationName })}</h1></Card.Title>
		<Card.Description>{m.oauth_consent_signed_in_as({ name: data.memberName })}</Card.Description>
	</Card.Header>
	<Card.Content class="flex flex-col gap-2 text-sm">
		<p>{m.oauth_consent_scopes()}</p>
		<ul class="list-disc ps-5">
			{#each data.scopes as scope (scope)}
				<li>{scopeLabel(scope)}</li>
			{/each}
		</ul>
	</Card.Content>
	<!-- No `use:enhance`: the answer is a redirect to the application's origin. -->
	<Card.Footer class="flex flex-col gap-2">
		<form method="POST" action="?/approve" class="w-full">
			<input type="hidden" name="request" value={data.request} />
			<Button type="submit" class="w-full">{m.oauth_consent_allow()}</Button>
		</form>
		<form method="POST" action="?/deny" class="w-full">
			<input type="hidden" name="request" value={data.request} />
			<Button type="submit" variant="outline" class="w-full">{m.oauth_consent_deny()}</Button>
		</form>
	</Card.Footer>
</Card.Root>
