<script lang="ts">
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<h1 class="text-2xl font-semibold">{m.account_title()}</h1>
<p class="mt-2 text-muted-foreground">{m.account_signed_in_as({ name: data.memberName })}</p>
