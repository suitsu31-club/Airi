<script lang="ts">
	import { enhance } from '$app/forms';
	import FormAlert from '#lib/components/form-alert.svelte';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { form }: PageProps = $props();
</script>

<Card.Root>
	<Card.Header>
		<Card.Title><h1>{m.enrolment_link_title()}</h1></Card.Title>
		<Card.Description>{m.enrolment_link_description()}</Card.Description>
	</Card.Header>
	<Card.Content class="flex flex-col gap-6">
		<FormAlert {form} />
		<form method="POST" action="?/start" use:enhance>
			<Button type="submit" class="w-full">{m.enrolment_link_continue()}</Button>
		</form>
	</Card.Content>
</Card.Root>
