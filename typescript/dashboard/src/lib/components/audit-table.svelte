<script lang="ts">
	import { formatDate, type SubjectView } from '#lib/admin.js';
	import { actionLabel } from '#lib/audit.js';
	import SubjectName from '#lib/components/subject-name.svelte';
	import * as Table from '#lib/components/ui/table/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/** Audit records, newest first; actor and subject columns only when `showSubjects`. */
	let {
		records,
		showSubjects
	}: {
		records: {
			id: string;
			occurredAt: string;
			action: string;
			actor: SubjectView | null;
			subject: SubjectView | null;
			ip: string | null;
			device: string;
			details: string;
		}[];
		showSubjects: boolean;
	} = $props();
</script>

<Table.Root>
	<Table.Header>
		<Table.Row>
			<Table.Head>{m.audit_when()}</Table.Head>
			<Table.Head>{m.audit_action()}</Table.Head>
			{#if showSubjects}
				<Table.Head>{m.audit_actor()}</Table.Head>
				<Table.Head>{m.audit_subject()}</Table.Head>
			{/if}
			<Table.Head>{m.audit_ip()}</Table.Head>
			<Table.Head>{m.audit_device()}</Table.Head>
			<Table.Head>{m.audit_details()}</Table.Head>
		</Table.Row>
	</Table.Header>
	<Table.Body>
		{#each records as record (record.id)}
			<Table.Row>
				<Table.Cell class="whitespace-nowrap text-muted-foreground">
					{formatDate(new Date(record.occurredAt))}
				</Table.Cell>
				<Table.Cell>{actionLabel(record.action)}</Table.Cell>
				{#if showSubjects}
					<!-- No actor: the system or an operator's CLI; no subject: none concerned. -->
					<Table.Cell>
						{#if record.actor}<SubjectName subject={record.actor} />{:else}
							<span class="text-muted-foreground">{m.audit_system()}</span>
						{/if}
					</Table.Cell>
					<Table.Cell>
						{#if record.subject}<SubjectName subject={record.subject} />{/if}
					</Table.Cell>
				{/if}
				<Table.Cell class="text-muted-foreground">{record.ip ?? ''}</Table.Cell>
				<Table.Cell class="text-muted-foreground">{record.device}</Table.Cell>
				<Table.Cell class="max-w-xs whitespace-normal">
					<code class="text-xs break-all">{record.details}</code>
				</Table.Cell>
			</Table.Row>
		{/each}
	</Table.Body>
</Table.Root>
