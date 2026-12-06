<script lang="ts">
	import { IconFilter, IconListSearch } from '@tabler/icons-svelte';
	import { AUDIT_ACTIONS } from '#lib/audit.js';
	import AuditTable from '#lib/components/audit-table.svelte';
	import DateTimePicker from '#lib/components/date-time-picker.svelte';
	import Deferred from '#lib/components/deferred.svelte';
	import FormAlert from '#lib/components/form-alert.svelte';
	import Pager from '#lib/components/pager.svelte';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<div class="flex flex-col gap-6">
	<h1 class="text-2xl font-semibold">{m.admin_audit()}</h1>

	<form method="GET" class="flex flex-wrap items-end gap-3">
		<Field.Field class="w-64">
			<Field.FieldLabel for="action">{m.audit_action()}</Field.FieldLabel>
			<Input
				id="action"
				name="action"
				list="audit-actions"
				value={data.filter.action}
				placeholder={m.audit_filter_action_hint()}
				autocomplete="off"
				spellcheck="false"
			/>
			<datalist id="audit-actions">
				{#each AUDIT_ACTIONS as action (action)}
					<option value={action}></option>
				{/each}
			</datalist>
		</Field.Field>
		<Field.Field class="w-48">
			<Field.FieldLabel for="actor">{m.audit_actor()}</Field.FieldLabel>
			<Input
				id="actor"
				name="actor"
				value={data.filter.actor}
				placeholder={m.audit_filter_who_hint()}
				autocomplete="off"
				autocapitalize="none"
				spellcheck="false"
			/>
		</Field.Field>
		<Field.Field class="w-48">
			<Field.FieldLabel for="subject">{m.audit_subject()}</Field.FieldLabel>
			<Input
				id="subject"
				name="subject"
				value={data.filter.subject}
				placeholder={m.audit_filter_who_hint()}
				autocomplete="off"
				autocapitalize="none"
				spellcheck="false"
			/>
		</Field.Field>
		<Field.Field class="w-80">
			<Field.FieldLabel for="since">{m.audit_filter_since()}</Field.FieldLabel>
			<DateTimePicker id="since" name="since" value={data.filter.since} />
		</Field.Field>
		<Field.Field class="w-80">
			<Field.FieldLabel for="until">{m.audit_filter_until()}</Field.FieldLabel>
			<DateTimePicker id="until" name="until" value={data.filter.until} />
		</Field.Field>
		<Button type="submit" variant="outline">
			<IconFilter data-icon="inline-start" />
			{m.audit_filter_submit()}
		</Button>
	</form>
	<p class="text-sm text-muted-foreground">{m.audit_filter_hint()}</p>

	<Deferred value={data.listing}>
		{#snippet children({ problem, records, nextPage })}
			{#if problem !== null}
				<FormAlert form={{ error: problem }} />
			{:else if records.length === 0}
				<Empty.Root class="border border-dashed">
					<Empty.Header>
						<Empty.Media variant="icon"><IconListSearch /></Empty.Media>
						<Empty.Title>{m.audit_none()}</Empty.Title>
					</Empty.Header>
				</Empty.Root>
			{:else}
				<AuditTable {records} showSubjects />
			{/if}
			<Pager next={nextPage} />
		{/snippet}
	</Deferred>
</div>
