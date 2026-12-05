<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { IconX } from '@tabler/icons-svelte';
	import { can } from '#lib/abilities.js';
	import { formatDate } from '#lib/admin.js';
	import FormAlert from '#lib/components/form-alert.svelte';
	import GroupPicker from '#lib/components/group-picker.svelte';
	import SubjectName from '#lib/components/subject-name.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Breadcrumb from '#lib/components/ui/breadcrumb/index.js';
	import { Checkbox } from '#lib/components/ui/checkbox/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Switch } from '#lib/components/ui/switch/index.js';
	import { formAction } from '#lib/form-action.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const mayWrite = $derived(can(data.abilities, 'membership.access_rules.write'));
	/** The groups the form will save; picking and removing change it before saving. */
	let groups = $derived(data.rule.groups);
	const saved = $derived(form && 'done' in form && form.done === 'saved');
</script>

<div class="flex flex-col gap-6">
	<Breadcrumb.Root>
		<Breadcrumb.List>
			<Breadcrumb.Item>
				<Breadcrumb.Link href={resolve('/(admin)/admin/access')}>{m.admin_access()}</Breadcrumb.Link>
			</Breadcrumb.Item>
			<Breadcrumb.Separator />
			<Breadcrumb.Item>
				<Breadcrumb.Page>{data.application.name}</Breadcrumb.Page>
			</Breadcrumb.Item>
		</Breadcrumb.List>
	</Breadcrumb.Root>

	<div class="flex flex-col gap-1">
		<h1 class="text-2xl font-semibold">{data.application.name}</h1>
		<p class="flex flex-wrap items-center gap-2 text-sm text-muted-foreground">
			{m.access_owner()}
			<SubjectName subject={data.rule.owner} />
			{#if data.rule.updatedAt}
				· {m.access_updated({ date: formatDate(data.rule.updatedAt) })}
			{/if}
		</p>
	</div>

	<FormAlert {form} />
	{#if saved}
		<Alert.Root><Alert.Description>{m.access_saved()}</Alert.Description></Alert.Root>
	{/if}

	<form method="POST" action={formAction('set')} use:enhance={() => ({ update }) => update({ reset: false })}>
		<Field.FieldGroup>
			<Field.Field orientation="horizontal">
				<Switch id="everyone" name="everyone" checked={data.rule.everyone} disabled={!mayWrite} />
				<Field.FieldContent>
					<Field.FieldLabel for="everyone">{m.access_everyone()}</Field.FieldLabel>
					<Field.FieldDescription>{m.access_everyone_hint()}</Field.FieldDescription>
				</Field.FieldContent>
			</Field.Field>

			<Field.FieldSet>
				<Field.FieldLegend>{m.access_groups()}</Field.FieldLegend>
				<Field.FieldDescription>{m.access_groups_hint()}</Field.FieldDescription>
				<ul class="flex flex-wrap gap-2">
					{#each groups as group (group.id)}
						<li>
							<input type="hidden" name="group_ids" value={group.id} />
							<Badge variant="secondary">
								{group.name}
								{#if mayWrite}
									<button
										type="button"
										aria-label={m.access_group_remove({ group: group.name })}
										onclick={() => (groups = groups.filter(({ id }) => id !== group.id))}
									>
										<IconX class="size-3" />
									</button>
								{/if}
							</Badge>
						</li>
					{:else}
						<li class="text-sm text-muted-foreground">{m.access_groups_none()}</li>
					{/each}
				</ul>
				{#if mayWrite}
					<div>
						<GroupPicker
							label={m.access_group_add()}
							onselect={(picked) => {
								if (picked !== null && !groups.some(({ id }) => id === picked.id)) {
									groups = [...groups, { id: picked.id, name: picked.name }];
								}
							}}
						/>
					</div>
				{/if}
			</Field.FieldSet>

			<Field.FieldSet>
				<Field.FieldLegend>{m.access_roles()}</Field.FieldLegend>
				<Field.FieldDescription>{m.access_roles_hint()}</Field.FieldDescription>
				{#if data.roles === null}
					{#each data.rule.roleIds as roleId (roleId)}
						<input type="hidden" name="role_ids" value={roleId} />
						<code class="text-xs">{roleId}</code>
					{:else}
						<p class="text-sm text-muted-foreground">{m.access_roles_none()}</p>
					{/each}
				{:else}
					<Field.FieldGroup class="gap-3">
						{#each data.roles as role (role.id)}
							<Field.Field orientation="horizontal">
								<Checkbox
									id="role-{role.id}"
									name="role_ids"
									value={role.id}
									checked={data.rule.roleIds.includes(role.id)}
									disabled={!mayWrite}
								/>
								<Field.FieldLabel for="role-{role.id}">
									{role.name}
									<Badge variant="outline">{role.scope === 'group' ? m.scope_group() : m.scope_organization()}</Badge>
								</Field.FieldLabel>
							</Field.Field>
						{/each}
					</Field.FieldGroup>
				{/if}
			</Field.FieldSet>

			{#if mayWrite}
				<Button type="submit" class="self-start">{m.save()}</Button>
			{/if}
		</Field.FieldGroup>
	</form>
</div>
