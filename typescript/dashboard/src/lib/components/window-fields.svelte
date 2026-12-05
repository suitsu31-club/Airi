<script lang="ts">
	import { dateInputValue, type WindowView } from '#lib/admin.js';
	import DateTimePicker from '#lib/components/date-time-picker.svelte';
	import * as Field from '#lib/components/ui/field/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/**
	 * The `valid_from` and `valid_until` fields of a validity window, in UTC
	 * (`windowOf` in `#lib/server/admin.ts` reads them). `id` keeps their IDs
	 * apart from another window's on the page.
	 */
	let { id, window }: { id: string; window?: WindowView | undefined } = $props();
</script>

<Field.FieldSet>
	<Field.FieldLegend variant="label">{m.window_legend()}</Field.FieldLegend>
	<Field.FieldDescription>{m.window_hint()}</Field.FieldDescription>
	<div class="grid gap-4">
		<Field.Field>
			<Field.FieldLabel for="{id}-from">{m.window_from()}</Field.FieldLabel>
			<DateTimePicker id="{id}-from" name="valid_from" value={dateInputValue(window?.validFrom)} />
		</Field.Field>
		<Field.Field>
			<Field.FieldLabel for="{id}-until">{m.window_until()}</Field.FieldLabel>
			<DateTimePicker id="{id}-until" name="valid_until" value={dateInputValue(window?.validUntil)} />
		</Field.Field>
	</div>
</Field.FieldSet>
