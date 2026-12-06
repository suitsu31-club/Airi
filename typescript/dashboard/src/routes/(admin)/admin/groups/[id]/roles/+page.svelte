<script lang="ts">
	import { resolve } from '$app/paths';
	import { IconShield } from '@tabler/icons-svelte';
	import { can, canInGroup } from '#lib/abilities.js';
	import ConfirmForm from '#lib/components/confirm-form.svelte';
	import Deferred from '#lib/components/deferred.svelte';
	import FormDialog from '#lib/components/form-dialog.svelte';
	import Pager from '#lib/components/pager.svelte';
	import RoleField from '#lib/components/role-field.svelte';
	import SubjectName from '#lib/components/subject-name.svelte';
	import UsernameField from '#lib/components/username-field.svelte';
	import WindowFields from '#lib/components/window-fields.svelte';
	import WindowText from '#lib/components/window-text.svelte';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import { toastResults } from '#lib/toast.svelte.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const mayGrantGroup = $derived(
		can(data.abilities, 'membership.grants.write') ||
			canInGroup(data.abilities, 'membership.group.grants.write', data.path)
	);
	const mayGrantOrganization = $derived(can(data.abilities, 'membership.grants.write'));

	// The lists show what changed.
	toastResults(
		() => form,
		() => null
	);
</script>

{#snippet role(grant: { roleId: string; roleName: string })}
	<a href={resolve('/(admin)/admin/roles/[id]', { id: grant.roleId })} class="font-medium underline-offset-4 hover:underline">
		{grant.roleName}
	</a>
{/snippet}

{#snippet none()}
	<Empty.Root class="border border-dashed">
		<Empty.Header>
			<Empty.Media variant="icon"><IconShield /></Empty.Media>
			<Empty.Title>{m.grants_none()}</Empty.Title>
		</Empty.Header>
	</Empty.Root>
{/snippet}

<div class="flex flex-col gap-8">
	<section class="flex flex-col gap-4">
		<div class="flex items-center gap-3">
			<div class="flex flex-col gap-1">
				<h2 class="text-xl font-semibold">{m.group_roles_members()}</h2>
				<p class="text-sm text-muted-foreground">{m.group_roles_members_description()}</p>
			</div>
			{#if mayGrantGroup && data.groupRoles.length > 0}
				<div class="ms-auto">
					<FormDialog
						action="?/grant_group"
						label={m.grant_create()}
						title={m.group_roles_grant_title({ group: data.group.name })}
						submit={m.grant_create()}
						variant="default"
					>
						<UsernameField id="grant-username" />
						<RoleField id="grant-role" roles={data.groupRoles} />
						<WindowFields id="grant" />
					</FormDialog>
				</div>
			{/if}
		</div>
		<Deferred value={data.groupGrants}>
			{#snippet children({ grants, nextPage })}
				{#if grants.length === 0}
					{@render none()}
				{:else}
					<Table.Root>
						<Table.Header>
							<Table.Row>
								<Table.Head>{m.grant_role()}</Table.Head>
								<Table.Head>{m.grant_holder()}</Table.Head>
								<Table.Head>{m.window_legend()}</Table.Head>
								{#if mayGrantGroup}<Table.Head><span class="sr-only">{m.actions()}</span></Table.Head>{/if}
							</Table.Row>
						</Table.Header>
						<Table.Body>
							{#each grants as grant, i (grant.id)}
								<Table.Row>
									<Table.Cell>{@render role(grant)}</Table.Cell>
									<Table.Cell><SubjectName subject={grant.subject} /></Table.Cell>
									<Table.Cell><WindowText window={grant.window} /></Table.Cell>
									{#if mayGrantGroup && grant.subject !== null}
										{@const fields = {
											role_id: grant.roleId,
											subject_kind: grant.subject.kind,
											subject_id: grant.subject.id
										}}
										<Table.Cell>
											<div class="flex justify-end gap-2">
												<FormDialog
													action="?/group_window"
													label={m.window_edit()}
													title={m.window_edit_title({ name: `${grant.roleName} · ${grant.subject.name}` })}
													submit={m.save()}
													{fields}
												>
													<WindowFields id="group-window-{i}" window={grant.window} />
												</FormDialog>
												<ConfirmForm
													action="?/revoke_group"
													label={m.grant_revoke()}
													title={m.grant_revoke_title({ role: grant.roleName, holder: grant.subject.name })}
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
				<Pager next={nextPage} />
			{/snippet}
		</Deferred>
	</section>

	<Deferred value={data.organizationGrants} rows={3}>
		{#snippet children(organization)}
			{#if organization !== null}
				<section class="flex flex-col gap-4">
					<div class="flex items-center gap-3">
						<div class="flex flex-col gap-1">
							<h2 class="text-xl font-semibold">{m.group_roles_organization()}</h2>
							<p class="text-sm text-muted-foreground">{m.group_roles_organization_description()}</p>
						</div>
						{#if mayGrantOrganization && data.organizationRoles.length > 0}
							<div class="ms-auto">
								<FormDialog
									action="?/grant_organization"
									label={m.grant_create()}
									title={m.group_roles_grant_organization_title({ group: data.group.name })}
									submit={m.grant_create()}
									variant="default"
								>
									<RoleField id="organization-role" roles={data.organizationRoles} />
									<WindowFields id="organization" />
								</FormDialog>
							</div>
						{/if}
					</div>
					{#if organization.grants.length === 0}
						{@render none()}
					{:else}
						<Table.Root>
							<Table.Header>
								<Table.Row>
									<Table.Head>{m.grant_role()}</Table.Head>
									<Table.Head>{m.window_legend()}</Table.Head>
									{#if mayGrantOrganization}<Table.Head><span class="sr-only">{m.actions()}</span></Table.Head>{/if}
								</Table.Row>
							</Table.Header>
							<Table.Body>
								{#each organization.grants as grant, i (grant.id)}
									<Table.Row>
										<Table.Cell>{@render role(grant)}</Table.Cell>
										<Table.Cell><WindowText window={grant.window} /></Table.Cell>
										{#if mayGrantOrganization}
											<Table.Cell>
												<div class="flex justify-end gap-2">
													<FormDialog
														action="?/organization_window"
														label={m.window_edit()}
														title={m.window_edit_title({ name: grant.roleName })}
														submit={m.save()}
														fields={{ role_id: grant.roleId }}
													>
														<WindowFields id="organization-window-{i}" window={grant.window} />
													</FormDialog>
													<ConfirmForm
														action="?/revoke_organization"
														label={m.grant_revoke()}
														title={m.grant_revoke_title({ role: grant.roleName, holder: data.group.name })}
														description={m.grant_revoke_description()}
														fields={{ role_id: grant.roleId }}
													/>
												</div>
											</Table.Cell>
										{/if}
									</Table.Row>
								{/each}
							</Table.Body>
						</Table.Root>
					{/if}
					<Pager next={organization.nextPage} param="org_page" />
				</section>
			{/if}
		{/snippet}
	</Deferred>
</div>
