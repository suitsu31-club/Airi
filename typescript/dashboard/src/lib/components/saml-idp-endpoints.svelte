<script lang="ts">
	import CopyButton from '#lib/components/copy-button.svelte';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/** What a SAML service provider is configured with: this identity provider's entity ID and endpoints. */
	let {
		entityId,
		metadataUrl,
		ssoUrl,
		sloUrl,
		id
	}: { entityId: string; metadataUrl: string; ssoUrl: string; sloUrl: string; id: string } = $props();
</script>

<Field.Field>
	<Field.FieldLabel for="{id}-idp-metadata-url">{m.application_saml_idp_metadata_url()}</Field.FieldLabel>
	<div class="flex w-full gap-2">
		<Input id="{id}-idp-metadata-url" value={metadataUrl} readonly />
		<CopyButton value={metadataUrl} />
	</div>
	<Field.FieldDescription>{m.application_saml_idp_metadata_url_hint()}</Field.FieldDescription>
</Field.Field>
<Field.Field>
	<Field.FieldLabel for="{id}-idp-entity-id">{m.application_saml_idp_entity_id()}</Field.FieldLabel>
	<div class="flex w-full gap-2">
		<Input id="{id}-idp-entity-id" value={entityId} readonly />
		<CopyButton value={entityId} />
	</div>
</Field.Field>
<Field.Field>
	<Field.FieldLabel for="{id}-idp-sso-url">{m.application_saml_idp_sso_url()}</Field.FieldLabel>
	<div class="flex w-full gap-2">
		<Input id="{id}-idp-sso-url" value={ssoUrl} readonly />
		<CopyButton value={ssoUrl} />
	</div>
</Field.Field>
<Field.Field>
	<Field.FieldLabel for="{id}-idp-slo-url">{m.application_saml_idp_slo_url()}</Field.FieldLabel>
	<div class="flex w-full gap-2">
		<Input id="{id}-idp-slo-url" value={sloUrl} readonly />
		<CopyButton value={sloUrl} />
	</div>
</Field.Field>
