<script lang="ts">
	import { can, canInGroup } from '#lib/abilities.js';
	import { formatDate } from '#lib/admin.js';
	import ConfirmForm from '#lib/components/confirm-form.svelte';
	import FormAlert from '#lib/components/form-alert.svelte';
	import FormDialog from '#lib/components/form-dialog.svelte';
	import Pager from '#lib/components/pager.svelte';
	import SubjectName from '#lib/components/subject-name.svelte';
	import UsernameField from '#lib/components/username-field.svelte';
	import WindowFields from '#lib/components/window-fields.svelte';
	import WindowText from '#lib/components/window-text.svelte';
	import * as Table from '#lib/components/ui/table/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const mayWrite = $derived(
		can(data.abilities, 'membership.groups.write') ||
			canInGroup(data.abilities, 'membership.group.members.write', data.path)
	);
</script>

<section class="flex flex-col gap-4">
	<div class="flex items-center gap-3">
		<h2 class="text-xl font-semibold">{m.group_tab_members()}</h2>
		<!-- Naming the member takes a member lookup: `membership.members.read`. -->
		{#if mayWrite && can(data.abilities, 'membership.members.read')}
			<div class="ms-auto">
				<FormDialog
					action="?/add"
					label={m.group_member_add()}
					title={m.group_member_add_title({ group: data.group.name })}
					submit={m.group_member_add()}
					variant="default"
				>
					<UsernameField id="add-username" />
					<WindowFields id="add" />
				</FormDialog>
			</div>
		{/if}
	</div>
	<FormAlert {form} />

	{#if data.memberships.length === 0}
		<p class="text-muted-foreground">{m.group_members_none()}</p>
	{:else}
		<Table.Root>
			<Table.Header>
				<Table.Row>
					<Table.Head>{m.members_name()}</Table.Head>
					<Table.Head>{m.window_legend()}</Table.Head>
					<Table.Head>{m.group_member_since()}</Table.Head>
					{#if mayWrite}<Table.Head><span class="sr-only">{m.actions()}</span></Table.Head>{/if}
				</Table.Row>
			</Table.Header>
			<Table.Body>
				{#each data.memberships as membership, i (membership.subject?.id ?? i)}
					<Table.Row>
						<Table.Cell><SubjectName subject={membership.subject} /></Table.Cell>
						<Table.Cell><WindowText window={membership.window} /></Table.Cell>
						<Table.Cell class="text-muted-foreground">
							{membership.createdAt ? formatDate(membership.createdAt) : ''}
						</Table.Cell>
						{#if mayWrite && membership.subject !== null}
							{@const fields = { subject_kind: membership.subject.kind, subject_id: membership.subject.id }}
							<Table.Cell>
								<div class="flex justify-end gap-2">
									<FormDialog
										action="?/set_window"
										label={m.window_edit()}
										title={m.window_edit_title({ name: membership.subject.name })}
										submit={m.save()}
										{fields}
									>
										<WindowFields id="window-{i}" window={membership.window} />
									</FormDialog>
									<ConfirmForm
										action="?/remove"
										label={m.group_member_remove()}
										title={m.group_member_remove_title({ name: membership.subject.name, group: data.group.name })}
										description={m.group_member_remove_description()}
										{fields}
									/>
								</div>
							</Table.Cell>
						{/if}
					</Table.Row>
				{/each}
			</Table.Body>
		</Table.Root>
	{/if}
	<Pager next={data.nextPage} />
</section>
