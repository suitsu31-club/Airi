<script lang="ts">
	import CopyButton from '#lib/components/copy-button.svelte';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/** The forward-auth endpoints a proxy application's reverse proxy asks, with copy buttons. */
	let { endpoint, nginxEndpoint, id }: { endpoint: string; nginxEndpoint: string; id: string } = $props();
</script>

<Field.Field>
	<Field.FieldLabel for="{id}-forward-auth">{m.application_forward_auth_endpoint()}</Field.FieldLabel>
	<div class="flex w-full gap-2">
		<Input id="{id}-forward-auth" value={endpoint} readonly />
		<CopyButton value={endpoint} />
	</div>
	<Field.FieldDescription>{m.application_forward_auth_endpoint_hint()}</Field.FieldDescription>
</Field.Field>
<Field.Field>
	<Field.FieldLabel for="{id}-forward-auth-nginx">{m.application_forward_auth_nginx_endpoint()}</Field.FieldLabel>
	<div class="flex w-full gap-2">
		<Input id="{id}-forward-auth-nginx" value={nginxEndpoint} readonly />
		<CopyButton value={nginxEndpoint} />
	</div>
	<Field.FieldDescription>{m.application_forward_auth_nginx_endpoint_hint()}</Field.FieldDescription>
</Field.Field>
