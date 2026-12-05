<script lang="ts">
	import { resolve } from '$app/paths';
	import { IconCheck } from '@tabler/icons-svelte';
	import { can } from '#lib/abilities.js';
	import Deferred from '#lib/components/deferred.svelte';
	import FormDialog from '#lib/components/form-dialog.svelte';
	import RoleFormFields from '#lib/components/role-form-fields.svelte';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import * as NativeSelect from '#lib/components/ui/native-select/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	const TITLES = { organization: m.scope_organization, group: m.scope_group };
</script>

<div class="flex flex-col gap-8">
	<div class="flex items-center gap-3">
		<h1 class="text-2xl font-semibold">{m.admin_roles()}</h1>
		{#if can(data.abilities, 'membership.roles.write')}
			<div class="ms-auto">
				<FormDialog
					action="?/create"
					label={m.role_create()}
					title={m.role_create()}
					description={m.role_create_description()}
					submit={m.role_create()}
					variant="default"
				>
					<Field.Field>
						<Field.FieldLabel for="create-scope">{m.grant_scope()}</Field.FieldLabel>
						<NativeSelect.Root id="create-scope" name="scope" class="w-full">
							<NativeSelect.Option value="organization">{m.scope_organization()}</NativeSelect.Option>
							<NativeSelect.Option value="group">{m.scope_group()}</NativeSelect.Option>
						</NativeSelect.Root>
					</Field.Field>
					<RoleFormFields id="create" />
				</FormDialog>
			</div>
		{/if}
	</div>

	<Deferred value={data.matrices} rows={8}>
		{#snippet children(matrices)}
			{#each matrices as matrix (matrix.scope)}
				<section class="flex flex-col gap-3">
					<h2 class="text-xl font-semibold">{TITLES[matrix.scope]()}</h2>
					<Table.Root>
						<Table.Header>
							<Table.Row>
								<Table.Head>{m.role_permission()}</Table.Head>
								{#each matrix.roles as role (role.id)}
									<Table.Head class="text-center">
										<a
											href={resolve('/(admin)/admin/roles/[id]', { id: role.id })}
											class="underline-offset-4 hover:underline"
										>
											{role.name}
										</a>
										{#if role.builtIn}
											<Badge variant="outline">{m.role_built_in()}</Badge>
										{/if}
									</Table.Head>
								{/each}
							</Table.Row>
						</Table.Header>
						<Table.Body>
							{#each matrix.permissions as permission, row (permission.name)}
								<Table.Row>
									<Table.Cell>
										<div class="flex flex-col">
											<code class="text-xs">{permission.name}</code>
											<span class="text-xs text-muted-foreground">{permission.description}</span>
										</div>
									</Table.Cell>
									{#each matrix.roles as role (role.id)}
										<Table.Cell class="text-center">
											{#if role.grants[row]}
												<IconCheck class="inline" aria-label={m.role_grants_permission()} />
											{/if}
										</Table.Cell>
									{/each}
								</Table.Row>
							{/each}
						</Table.Body>
					</Table.Root>
				</section>
			{/each}
		{/snippet}
	</Deferred>
</div>
