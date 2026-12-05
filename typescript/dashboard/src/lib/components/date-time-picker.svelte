<script lang="ts">
	import { IconCalendar, IconX } from '@tabler/icons-svelte';
	import { DateFormatter, parseDate, type DateValue } from '@internationalized/date';
	import { Button } from '#lib/components/ui/button/index.js';
	import { Calendar } from '#lib/components/ui/calendar/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import * as Popover from '#lib/components/ui/popover/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import { getLocale } from '#lib/paraglide/runtime.js';

	/**
	 * A date and time in UTC, posted as the form field `name` in the format of
	 * a `datetime-local` input (`dateOf` in `#lib/server/admin.ts` reads it),
	 * or empty without a date. `value` is the first value in that format;
	 * `id` is the date button's, for its label. Unless `required`, the date
	 * can be cleared.
	 */
	let {
		id,
		name,
		value = '',
		required = false
	}: { id: string; name: string; value?: string; required?: boolean } = $props();

	// Follow `value` when the page hands a new one; picking overrides it until then.
	let date = $derived<DateValue | undefined>(value === '' ? undefined : parseDate(value.slice(0, 10)));
	let time = $derived(value === '' ? '00:00' : value.slice(11, 16));
	let open = $state(false);

	const format = $derived(new DateFormatter(getLocale(), { dateStyle: 'medium', timeZone: 'UTC' }));
</script>

<input type="hidden" {name} value={date === undefined ? '' : `${date.toString()}T${time || '00:00'}`} />
<div class="flex gap-2">
	<Popover.Root bind:open>
		<Popover.Trigger {id}>
			{#snippet child({ props })}
				<Button
					{...props}
					variant="outline"
					data-empty={date === undefined}
					class="flex-1 justify-between font-normal data-[empty=true]:text-muted-foreground"
				>
					{date === undefined ? m.date_picker_placeholder() : format.format(date.toDate('UTC'))}
					<IconCalendar data-icon="inline-end" />
				</Button>
			{/snippet}
		</Popover.Trigger>
		<Popover.Content class="w-auto overflow-hidden p-0" align="start">
			<Calendar
				type="single"
				bind:value={() => date, (picked) => (date = picked)}
				locale={getLocale()}
				captionLayout="dropdown"
				onValueChange={() => (open = false)}
			/>
		</Popover.Content>
	</Popover.Root>
	<Input
		type="time"
		aria-label={m.date_picker_time()}
		title={m.date_picker_time()}
		bind:value={() => time, (picked) => (time = picked)}
		disabled={date === undefined}
		class="w-28 appearance-none [&::-webkit-calendar-picker-indicator]:hidden"
	/>
	{#if !required && date !== undefined}
		<Button variant="ghost" size="icon" aria-label={m.date_picker_clear()} onclick={() => (date = undefined)}>
			<IconX />
		</Button>
	{/if}
</div>
