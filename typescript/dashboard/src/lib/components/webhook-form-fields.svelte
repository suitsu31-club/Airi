<script lang="ts">
	import { Checkbox } from '#lib/components/ui/checkbox/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import { Switch } from '#lib/components/ui/switch/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/**
	 * The fields of a webhook endpoint's form: its URL, the event types it
	 * gets, and, for an existing endpoint, whether it is enabled. `id`
	 * prefixes the controls' IDs.
	 */
	let {
		id,
		eventTypes,
		endpoint,
		disabled = false
	}: {
		id: string;
		/** Every event type an endpoint can subscribe to. */
		eventTypes: readonly string[];
		endpoint?: { url: string; eventTypes: readonly string[]; enabled: boolean } | undefined;
		disabled?: boolean;
	} = $props();
</script>

<Field.Field>
	<Field.FieldLabel for="{id}-url">{m.webhook_url()}</Field.FieldLabel>
	<Input
		id="{id}-url"
		name="url"
		type="url"
		placeholder="https://"
		value={endpoint?.url ?? ''}
		autocomplete="off"
		required
		{disabled}
	/>
	<Field.FieldDescription>{m.webhook_url_hint()}</Field.FieldDescription>
</Field.Field>
<Field.FieldSet>
	<Field.FieldLegend variant="label">{m.webhook_event_types()}</Field.FieldLegend>
	<Field.FieldDescription>{m.webhook_event_types_hint()}</Field.FieldDescription>
	<Field.FieldGroup class="gap-3">
		{#each eventTypes as type (type)}
			<Field.Field orientation="horizontal">
				<Checkbox
					id="{id}-event-{type}"
					name="event_types"
					value={type}
					checked={endpoint?.eventTypes.includes(type) ?? false}
					{disabled}
				/>
				<Field.FieldLabel for="{id}-event-{type}"><code class="text-xs">{type}</code></Field.FieldLabel>
			</Field.Field>
		{/each}
	</Field.FieldGroup>
</Field.FieldSet>
{#if endpoint !== undefined}
	<Field.Field orientation="horizontal">
		<Switch id="{id}-enabled" name="enabled" checked={endpoint.enabled} {disabled} />
		<Field.FieldContent>
			<Field.FieldLabel for="{id}-enabled">{m.webhook_enabled()}</Field.FieldLabel>
			<Field.FieldDescription>{m.webhook_enabled_hint()}</Field.FieldDescription>
		</Field.FieldContent>
	</Field.Field>
{/if}
