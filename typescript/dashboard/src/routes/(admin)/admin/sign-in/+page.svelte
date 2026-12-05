<script lang="ts">
	import { enhance } from '$app/forms';
	import { can } from '#lib/abilities.js';
	import FormAlert from '#lib/components/form-alert.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { Checkbox } from '#lib/components/ui/checkbox/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import { Switch } from '#lib/components/ui/switch/index.js';
	import { formAction } from '#lib/form-action.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const mayWrite = $derived(can(data.abilities, 'auth.settings.write'));
	const done = $derived(form && 'done' in form ? form.done : null);

	function methodLabel(method: (typeof data.methods)[number]): string {
		switch (method) {
			case 'password':
				return m.sign_in_settings_method_password();
			case 'totp':
				return m.sign_in_settings_method_totp();
			case 'recovery_code':
				return m.sign_in_settings_method_recovery_code();
			case 'passkey':
				return m.sign_in_settings_method_passkey();
			case 'email_code':
				return m.sign_in_settings_method_email_code();
			case 'magic_link':
				return m.sign_in_settings_method_magic_link();
			case 'upstream':
				return m.sign_in_settings_method_upstream();
		}
	}
</script>

<div class="flex flex-col gap-6">
	<div class="flex flex-col gap-1">
		<h1 class="text-2xl font-semibold">{m.admin_sign_in()}</h1>
		<p class="text-muted-foreground">{m.sign_in_settings_description()}</p>
	</div>

	<FormAlert {form} />
	{#if done === 'policy'}
		<Alert.Root><Alert.Description>{m.sign_in_settings_policy_saved()}</Alert.Description></Alert.Root>
	{:else if done === 'sessions'}
		<Alert.Root><Alert.Description>{m.sign_in_settings_sessions_saved()}</Alert.Description></Alert.Root>
	{/if}

	<Card.Root>
		<Card.Header>
			<Card.Title><h2>{m.sign_in_settings_policy()}</h2></Card.Title>
		</Card.Header>
		<Card.Content>
			<form method="POST" action={formAction('policy')} use:enhance={() => ({ update }) => update({ reset: false })}>
				<Field.FieldGroup>
					<Field.FieldSet>
						<Field.FieldLegend variant="label">{m.sign_in_settings_methods()}</Field.FieldLegend>
						<Field.FieldDescription>{m.sign_in_settings_methods_hint()}</Field.FieldDescription>
						<Field.FieldGroup class="gap-3">
							{#each data.methods as method (method)}
								<Field.Field orientation="horizontal">
									<Checkbox
										id="method-{method}"
										name="methods"
										value={method}
										checked={data.policy.methods.includes(method)}
										disabled={!mayWrite}
									/>
									<Field.FieldLabel for="method-{method}">{methodLabel(method)}</Field.FieldLabel>
								</Field.Field>
							{/each}
						</Field.FieldGroup>
					</Field.FieldSet>

					<Field.Field orientation="horizontal">
						<Switch
							id="require-second-factor"
							name="require_second_factor"
							checked={data.policy.requireSecondFactor}
							disabled={!mayWrite}
						/>
						<Field.FieldContent>
							<Field.FieldLabel for="require-second-factor">{m.sign_in_settings_require_second_factor()}</Field.FieldLabel>
							<Field.FieldDescription>{m.sign_in_settings_require_second_factor_hint()}</Field.FieldDescription>
						</Field.FieldContent>
					</Field.Field>

					<Field.FieldSet>
						<Field.FieldLegend variant="label">{m.sign_in_settings_second_factor_roles()}</Field.FieldLegend>
						<Field.FieldDescription>{m.sign_in_settings_second_factor_roles_hint()}</Field.FieldDescription>
						{#if data.roles === null}
							{#each data.policy.secondFactorRoleIds as roleId (roleId)}
								<input type="hidden" name="second_factor_role_ids" value={roleId} />
								<code class="text-xs">{roleId}</code>
							{:else}
								<p class="text-sm text-muted-foreground">{m.sign_in_settings_second_factor_roles_none()}</p>
							{/each}
						{:else}
							<Field.FieldGroup class="gap-3">
								{#each data.roles as role (role.id)}
									<Field.Field orientation="horizontal">
										<Checkbox
											id="second-factor-role-{role.id}"
											name="second_factor_role_ids"
											value={role.id}
											checked={data.policy.secondFactorRoleIds.includes(role.id)}
											disabled={!mayWrite}
										/>
										<Field.FieldLabel for="second-factor-role-{role.id}">{role.name}</Field.FieldLabel>
									</Field.Field>
								{/each}
							</Field.FieldGroup>
						{/if}
					</Field.FieldSet>

					<Field.Field orientation="horizontal">
						{#if data.abilities.root}
							<Switch id="permit-root" name="permit_root_sign_in" checked={data.policy.permitRootSignIn} />
						{:else}
							<!-- Only root may change it; a disabled switch posts nothing, so keep the current value. -->
							{#if data.policy.permitRootSignIn}
								<input type="hidden" name="permit_root_sign_in" value="on" />
							{/if}
							<Switch id="permit-root" checked={data.policy.permitRootSignIn} disabled />
						{/if}
						<Field.FieldContent>
							<Field.FieldLabel for="permit-root">{m.sign_in_settings_permit_root()}</Field.FieldLabel>
							<Field.FieldDescription>{m.sign_in_settings_permit_root_hint()}</Field.FieldDescription>
						</Field.FieldContent>
					</Field.Field>

					{#if mayWrite}
						<Button type="submit" class="self-start">{m.save()}</Button>
					{/if}
				</Field.FieldGroup>
			</form>
		</Card.Content>
	</Card.Root>

	<Card.Root>
		<Card.Header>
			<Card.Title><h2>{m.sign_in_settings_sessions()}</h2></Card.Title>
			<Card.Description>{m.sign_in_settings_sessions_hint()}</Card.Description>
		</Card.Header>
		<Card.Content>
			<form method="POST" action={formAction('sessions')} use:enhance={() => ({ update }) => update({ reset: false })}>
				<Field.FieldGroup>
					<div class="grid gap-4 sm:grid-cols-2">
						<Field.Field>
							<Field.FieldLabel for="idle-hours">{m.sign_in_settings_idle_hours()}</Field.FieldLabel>
							<Input
								id="idle-hours"
								name="idle_hours"
								type="number"
								min="1"
								step="1"
								value={data.session.idleHours}
								required
								disabled={!mayWrite}
							/>
						</Field.Field>
						<Field.Field>
							<Field.FieldLabel for="absolute-hours">{m.sign_in_settings_absolute_hours()}</Field.FieldLabel>
							<Input
								id="absolute-hours"
								name="absolute_hours"
								type="number"
								min="1"
								step="1"
								value={data.session.absoluteHours}
								required
								disabled={!mayWrite}
							/>
						</Field.Field>
					</div>
					{#if mayWrite}
						<Button type="submit" class="self-start">{m.save()}</Button>
					{/if}
				</Field.FieldGroup>
			</form>
		</Card.Content>
	</Card.Root>
</div>
