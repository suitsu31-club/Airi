<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { IconShield } from '@tabler/icons-svelte';
	import { can } from '#lib/abilities.js';
	import ConfirmForm from '#lib/components/confirm-form.svelte';
	import Deferred from '#lib/components/deferred.svelte';
	import FormDialog from '#lib/components/form-dialog.svelte';
	import GroupField from '#lib/components/group-field.svelte';
	import Pager from '#lib/components/pager.svelte';
	import RoleFormFields from '#lib/components/role-form-fields.svelte';
	import SubjectName from '#lib/components/subject-name.svelte';
	import UsernameField from '#lib/components/username-field.svelte';
	import WindowFields from '#lib/components/window-fields.svelte';
	import WindowText from '#lib/components/window-text.svelte';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { Checkbox } from '#lib/components/ui/checkbox/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { formAction } from '#lib/form-action.js';
	import { m } from '#lib/paraglide/messages.js';
	import { toastResults } from '#lib/toast.svelte.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const role = $derived(data.role);
	const mayEdit = $derived(role.editable && can(data.abilities, 'membership.roles.write'));
	const mayGrant = $derived(can(data.abilities, 'membership.grants.write'));

	// Grants show in the list of holders.
	toastResults(
		() => form,
		(result) => (result.done === 'updated' ? m.role_updated() : null)
	);
</script>

<div class="flex flex-col gap-8">
	<div class="flex flex-wrap items-center gap-3">
		<h1 class="text-2xl font-semibold">{role.name}</h1>
		<Badge variant="secondary">{role.scope === 'group' ? m.scope_group() : m.scope_organization()}</Badge>
		{#if !role.editable}<Badge variant="outline">{m.role_built_in()}</Badge>{/if}
		{#if mayEdit}
			<div class="ms-auto">
				<ConfirmForm
					action="?/delete"
					label={m.role_delete()}
					title={m.role_delete_title({ role: role.name })}
					description={m.role_delete_description()}
				/>
			</div>
		{/if}
	</div>

	<Card.Root>
		<Card.Header>
			<Card.Title><h2>{m.role_permissions()}</h2></Card.Title>
			{#if role.description}
				<Card.Description>{role.description}</Card.Description>
			{/if}
		</Card.Header>
		<Card.Content>
			{#if role.privileged}
				<p class="text-sm text-muted-foreground">{m.role_privileged_permissions()}</p>
			{:else}
				<form method="POST" action={formAction('update')} use:enhance={() => ({ update }) => update({ reset: false })}>
					<Field.FieldGroup>
						{#if mayEdit}
							<RoleFormFields id="role" {role} />
						{/if}
						<Field.FieldSet>
							<Field.FieldLegend variant="label">{m.role_permissions()}</Field.FieldLegend>
							<Field.FieldGroup class="gap-3">
								{#each data.permissions as permission (permission.name)}
									<Field.Field orientation="horizontal">
										<Checkbox
											id="permission-{permission.name}"
											name="permissions"
											value={permission.name}
											checked={role.permissions.includes(permission.name)}
											disabled={!mayEdit}
										/>
										<Field.FieldContent>
											<Field.FieldLabel for="permission-{permission.name}">
												<code class="text-xs">{permission.name}</code>
											</Field.FieldLabel>
											<Field.FieldDescription>{permission.description}</Field.FieldDescription>
										</Field.FieldContent>
									</Field.Field>
								{/each}
							</Field.FieldGroup>
						</Field.FieldSet>
						{#if mayEdit}
							<Button type="submit" class="self-start">{m.save()}</Button>
						{/if}
					</Field.FieldGroup>
				</form>
			{/if}
		</Card.Content>
	</Card.Root>

	{#if role.scope === 'group'}
		<p class="text-muted-foreground">{m.role_group_grants_elsewhere()}</p>
	{:else if data.holders !== null}
		<Deferred value={data.holders}>
			{#snippet children(holders)}
				{#if holders !== null}
					<section class="flex flex-col gap-4">
						<div class="flex flex-wrap items-center gap-3">
							<h2 class="text-xl font-semibold">{m.role_holders()}</h2>
							{#if mayGrant}
								<div class="ms-auto flex gap-2">
									<!-- Naming the member takes a member lookup: `membership.members.read`. -->
									{#if can(data.abilities, 'membership.members.read')}
										<FormDialog
											action="?/grant_member"
											label={m.role_grant_member()}
											title={m.role_grant_member_title({ role: role.name })}
											description={role.privileged ? m.role_privileged_grant() : undefined}
											submit={m.grant_create()}
										>
											<UsernameField id="grant-username" />
											{#if !role.privileged}
												<WindowFields id="grant-member" />
											{/if}
										</FormDialog>
									{/if}
									{#if !role.privileged}
										<FormDialog
											action="?/grant_group"
											label={m.role_grant_group()}
											title={m.role_grant_group_title({ role: role.name })}
											description={m.group_roles_organization_description()}
											submit={m.grant_create()}
										>
											<GroupField name="group_id" label={m.grant_group()} />
											<WindowFields id="grant-group" />
										</FormDialog>
									{/if}
								</div>
							{/if}
						</div>
						{#if holders.grants.length === 0}
							<Empty.Root class="border border-dashed">
								<Empty.Header>
									<Empty.Media variant="icon"><IconShield /></Empty.Media>
									<Empty.Title>{m.grants_none()}</Empty.Title>
								</Empty.Header>
							</Empty.Root>
						{:else}
							<Table.Root>
								<Table.Header>
									<Table.Row>
										<Table.Head>{m.grant_holder()}</Table.Head>
										<Table.Head>{m.window_legend()}</Table.Head>
										{#if mayGrant}<Table.Head><span class="sr-only">{m.actions()}</span></Table.Head>{/if}
									</Table.Row>
								</Table.Header>
								<Table.Body>
									{#each holders.grants as grant, i (grant.id)}
										<Table.Row>
											<Table.Cell>
												{#if grant.holder?.kind === 'group'}
													<a
														href={resolve('/(admin)/admin/groups/[id]', { id: grant.holder.id })}
														class="font-medium underline-offset-4 hover:underline"
													>
														{grant.holder.name}
													</a>
													<Badge variant="outline">{m.grant_group()}</Badge>
												{:else}
													<SubjectName subject={grant.holder} />
												{/if}
											</Table.Cell>
											<Table.Cell><WindowText window={grant.window} /></Table.Cell>
											{#if mayGrant && grant.holder !== null}
												{@const fields = { subject_kind: grant.holder.kind, subject_id: grant.holder.id }}
												<Table.Cell>
													<div class="flex justify-end gap-2">
														{#if !role.privileged}
															<FormDialog
																action="?/set_window"
																label={m.window_edit()}
																title={m.window_edit_title({ name: grant.holder.name })}
																submit={m.save()}
																{fields}
															>
																<WindowFields id="window-{i}" window={grant.window} />
															</FormDialog>
														{/if}
														<ConfirmForm
															action="?/revoke"
															label={m.grant_revoke()}
															title={m.grant_revoke_title({ role: role.name, holder: grant.holder.name })}
															description={m.grant_revoke_description()}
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
						<Pager next={holders.nextPage} />
					</section>
				{/if}
			{/snippet}
		</Deferred>
	{/if}
</div>
