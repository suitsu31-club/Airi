<script lang="ts">
	import { resolve } from '$app/paths';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<h1 class="text-2xl font-semibold">{m.account_title()}</h1>
<p class="mt-2 text-muted-foreground">{m.account_signed_in_as({ name: data.memberName })}</p>
<nav class="mt-6">
	<a href={resolve('/(account)/account/groups')} class="underline-offset-4 hover:underline">{m.groups_title()}</a>
</nav>
