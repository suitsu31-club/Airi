<script lang="ts">
	import { enhance } from '$app/forms';
	import { formatDate } from '#lib/admin.js';
	import ConfirmForm from '#lib/components/confirm-form.svelte';
	import CopyButton from '#lib/components/copy-button.svelte';
	import FormAlert from '#lib/components/form-alert.svelte';
	import FormDialog from '#lib/components/form-dialog.svelte';
	import PasskeyButton from '#lib/components/passkey-button.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import type { FormError } from '#lib/form-error.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	/** A failure of the passkey ceremony in the browser. */
	let clientError = $state<FormError | null>(null);
	/** The authenticator being enrolled; it stays while a wrong code is retried. */
	let enrolment = $state<{ uri: string; secret: string; qr: string } | null>(null);
	$effect(() => {
		if (form?.totp) enrolment = form.totp;
		else if (form?.recoveryCodes) enrolment = null;
	});

	const done = $derived(form?.done ?? null);
	const recoveryCodes = $derived(form?.recoveryCodes ?? null);
	const sessionsEnded = $derived(form?.sessionsEnded ?? 0);
	const unlinked = $derived(
		data.providers.filter(({ id }) => !data.identities.some(({ providerId }) => providerId === id))
	);
</script>

{#snippet when(date: Date | null)}
	{date ? formatDate(date) : m.security_never()}
{/snippet}

<div class="flex flex-col gap-8" onsubmitcapture={() => (clientError = null)}>
	<div class="flex flex-col gap-1">
		<h1 class="text-2xl font-semibold">{m.security_title()}</h1>
		<p class="text-muted-foreground">{m.security_description()}</p>
	</div>

	<FormAlert form={clientError ?? form} />
	{#if done === 'passkey_added'}
		<Alert.Root><Alert.Description>{m.security_passkey_added()}</Alert.Description></Alert.Root>
	{:else if done === 'passkey_renamed'}
		<Alert.Root><Alert.Description>{m.security_passkey_renamed()}</Alert.Description></Alert.Root>
	{:else if done === 'passkey_removed'}
		<Alert.Root><Alert.Description>{m.security_passkey_removed()}</Alert.Description></Alert.Root>
	{:else if done === 'password_set'}
		<Alert.Root>
			<Alert.Description>{m.security_password_saved({ count: sessionsEnded })}</Alert.Description>
		</Alert.Root>
	{:else if done === 'totp_removed'}
		<Alert.Root><Alert.Description>{m.security_totp_removed()}</Alert.Description></Alert.Root>
	{:else if done === 'upstream_unlinked'}
		<Alert.Root><Alert.Description>{m.security_upstream_unlinked()}</Alert.Description></Alert.Root>
	{/if}
	{#if form === null && data.upstreamMessage !== null}
		<Alert.Root variant={data.upstreamMessage === 'accepted' ? 'default' : 'destructive'}>
			<Alert.Description>
				{#if data.upstreamMessage === 'accepted'}
					{m.security_upstream_accepted()}
				{:else if data.upstreamMessage === 'rejected'}
					{m.security_upstream_rejected()}
				{:else if data.upstreamMessage === 'taken'}
					{m.upstream_taken()}
				{:else if data.upstreamMessage === 'cancelled'}
					{m.upstream_cancelled()}
				{:else}
					{m.upstream_failed()}
				{/if}
			</Alert.Description>
		</Alert.Root>
	{/if}
	{#if recoveryCodes !== null}
		<Alert.Root>
			<Alert.Title>{m.security_recovery_codes()}</Alert.Title>
			<Alert.Description class="flex flex-col gap-3">
				<p>{m.security_recovery_codes_once()}</p>
				<pre class="font-mono text-sm">{recoveryCodes.join('\n')}</pre>
				<CopyButton value={recoveryCodes.join('\n')} />
			</Alert.Description>
		</Alert.Root>
	{/if}

	<Card.Root>
		<Card.Header>
			<Card.Title><h2>{m.security_passkeys()}</h2></Card.Title>
			<Card.Description>{m.security_passkeys_description()}</Card.Description>
		</Card.Header>
		<Card.Content>
			{#if data.passkeys.length === 0}
				<p class="text-muted-foreground">{m.security_passkeys_none()}</p>
			{:else}
				<Table.Root>
					<Table.Header>
						<Table.Row>
							<Table.Head>{m.security_passkey_name()}</Table.Head>
							<Table.Head>{m.created_at()}</Table.Head>
							<Table.Head>{m.security_last_used()}</Table.Head>
							<Table.Head><span class="sr-only">{m.actions()}</span></Table.Head>
						</Table.Row>
					</Table.Header>
					<Table.Body>
						{#each data.passkeys as passkey (passkey.id)}
							{@const fields = { passkey_id: passkey.id }}
							<Table.Row>
								<Table.Cell>
									<span class="flex flex-wrap items-center gap-2">
										{passkey.name}
										{#if passkey.synced}<Badge variant="secondary">{m.security_passkey_synced()}</Badge>{/if}
									</span>
								</Table.Cell>
								<Table.Cell class="text-muted-foreground">{@render when(passkey.createdAt)}</Table.Cell>
								<Table.Cell class="text-muted-foreground">{@render when(passkey.lastUsedAt)}</Table.Cell>
								<Table.Cell>
									<div class="flex justify-end gap-2">
										<FormDialog
											action="?/rename_passkey"
											label={m.security_passkey_rename()}
											title={m.security_passkey_rename_title({ name: passkey.name })}
											submit={m.save()}
											{fields}
										>
											<Field.Field>
												<Field.FieldLabel for="passkey-name-{passkey.id}">
													{m.security_passkey_name()}
												</Field.FieldLabel>
												<Input id="passkey-name-{passkey.id}" name="name" value={passkey.name} required />
											</Field.Field>
										</FormDialog>
										<ConfirmForm
											action="?/delete_passkey"
											label={m.security_passkey_remove()}
											title={m.security_passkey_remove_title({ name: passkey.name })}
											description={m.security_passkey_remove_description()}
											{fields}
										/>
									</div>
								</Table.Cell>
							</Table.Row>
						{/each}
					</Table.Body>
				</Table.Root>
			{/if}
		</Card.Content>
		<Card.Footer>
			<div class="w-full sm:w-auto">
				<PasskeyButton mode="enrol" label={m.security_passkey_add()} onerror={(e) => (clientError = e)} />
			</div>
		</Card.Footer>
	</Card.Root>

	<Card.Root>
		<Card.Header>
			<Card.Title><h2>{m.security_password()}</h2></Card.Title>
			<Card.Description>
				{data.passwordChangedAt
					? m.security_password_set_at({ date: formatDate(data.passwordChangedAt) })
					: m.security_password_none()}
			</Card.Description>
		</Card.Header>
		<Card.Footer>
			<FormDialog
				action="?/set_password"
				label={data.passwordChangedAt ? m.security_password_change() : m.security_password_create()}
				title={m.security_password()}
				description={m.security_password_description()}
				submit={m.save()}
			>
				<Field.Field>
					<Field.FieldLabel for="password">{m.security_password_new()}</Field.FieldLabel>
					<Input id="password" name="password" type="password" autocomplete="new-password" required />
				</Field.Field>
				<Field.Field>
					<Field.FieldLabel for="confirm">{m.security_password_confirm()}</Field.FieldLabel>
					<Input id="confirm" name="confirm" type="password" autocomplete="new-password" required />
				</Field.Field>
			</FormDialog>
		</Card.Footer>
	</Card.Root>

	<Card.Root>
		<Card.Header>
			<Card.Title><h2>{m.security_two_factor()}</h2></Card.Title>
			<Card.Description>{m.security_two_factor_description()}</Card.Description>
		</Card.Header>
		<Card.Content class="flex flex-col gap-6">
			<div class="flex flex-wrap items-center gap-3">
				<div class="flex flex-col gap-1">
					<h3 class="font-medium">{m.security_totp()}</h3>
					<p class="text-sm text-muted-foreground">
						{#if data.totp}
							{m.security_totp_enrolled({ date: formatDate(data.totp.enrolledAt) })}
							{#if data.totp.lastUsedAt}
								{m.security_totp_last_used({ date: formatDate(data.totp.lastUsedAt) })}
							{/if}
						{:else}
							{m.security_totp_none()}
						{/if}
					</p>
				</div>
				<div class="ms-auto flex gap-2">
					<form method="POST" action="?/totp_start" use:enhance>
						<Button type="submit" variant="outline" size="sm">
							{data.totp ? m.security_totp_replace() : m.security_totp_add()}
						</Button>
					</form>
					{#if data.totp}
						<ConfirmForm
							action="?/totp_delete"
							label={m.security_totp_remove()}
							title={m.security_totp_remove_title()}
							description={m.security_totp_remove_description()}
						/>
					{/if}
				</div>
			</div>

			{#if enrolment !== null}
				<div class="flex flex-col gap-4 rounded-lg border p-4">
					<p class="text-sm">{m.security_totp_scan()}</p>
					<!-- Inline SVG rendered on the server from app-server's URI: the CSP blocks `data:` images. -->
					<div class="size-48 [&>svg]:size-full">{@html enrolment.qr}</div>
					<Field.Field>
						<Field.FieldLabel for="totp-secret">{m.security_totp_secret()}</Field.FieldLabel>
						<div class="flex w-full gap-2">
							<Input id="totp-secret" value={enrolment.secret} readonly class="font-mono" />
							<CopyButton value={enrolment.secret} />
						</div>
					</Field.Field>
					<form method="POST" action="?/totp_confirm" use:enhance>
						<Field.FieldGroup>
							<Field.Field>
								<Field.FieldLabel for="totp-code">{m.security_totp_code()}</Field.FieldLabel>
								<Input
									id="totp-code"
									name="code"
									autocomplete="one-time-code"
									inputmode="numeric"
									required
								/>
							</Field.Field>
							<Button type="submit" class="self-start">{m.security_totp_confirm()}</Button>
						</Field.FieldGroup>
					</form>
				</div>
			{/if}

			<div class="flex flex-wrap items-center gap-3">
				<div class="flex flex-col gap-1">
					<h3 class="font-medium">{m.security_recovery()}</h3>
					<p class="text-sm text-muted-foreground">
						{m.security_recovery_left({ count: data.recoveryCodesLeft })}
					</p>
				</div>
				<div class="ms-auto">
					<ConfirmForm
						action="?/recovery_regenerate"
						label={m.security_recovery_regenerate()}
						title={m.security_recovery_regenerate_title()}
						description={m.security_recovery_regenerate_description()}
						variant="outline"
					/>
				</div>
			</div>
		</Card.Content>
	</Card.Root>

	<Card.Root>
		<Card.Header>
			<Card.Title><h2>{m.security_upstream()}</h2></Card.Title>
			<Card.Description>{m.security_upstream_description()}</Card.Description>
		</Card.Header>
		<Card.Content>
			{#if data.identities.length === 0}
				<p class="text-muted-foreground">{m.security_upstream_none()}</p>
			{:else}
				<Table.Root>
					<Table.Header>
						<Table.Row>
							<Table.Head>{m.security_upstream_provider()}</Table.Head>
							<Table.Head>{m.security_upstream_account()}</Table.Head>
							<Table.Head>{m.security_upstream_linked_at()}</Table.Head>
							<Table.Head>{m.security_last_used()}</Table.Head>
							<Table.Head><span class="sr-only">{m.actions()}</span></Table.Head>
						</Table.Row>
					</Table.Header>
					<Table.Body>
						{#each data.identities as identity (identity.id)}
							<Table.Row>
								<Table.Cell>{identity.providerName}</Table.Cell>
								<Table.Cell>{identity.label ?? '—'}</Table.Cell>
								<Table.Cell class="text-muted-foreground">{@render when(identity.createdAt)}</Table.Cell>
								<Table.Cell class="text-muted-foreground">{@render when(identity.lastUsedAt)}</Table.Cell>
								<Table.Cell>
									<div class="flex justify-end">
										<ConfirmForm
											action="?/unlink_upstream"
											label={m.security_upstream_unlink()}
											title={m.security_upstream_unlink_title({ provider: identity.providerName })}
											description={m.security_upstream_unlink_description()}
											fields={{ identity_id: identity.id }}
										/>
									</div>
								</Table.Cell>
							</Table.Row>
						{/each}
					</Table.Body>
				</Table.Root>
			{/if}
		</Card.Content>
		{#if unlinked.length > 0}
			<Card.Footer>
				<!-- Not enhanced: the action redirects to the provider. -->
				<form method="POST" action="?/link_upstream" class="flex flex-wrap gap-2">
					{#each unlinked as provider (provider.id)}
						<Button type="submit" variant="outline" name="provider" value={provider.id}>
							{m.security_upstream_link({ provider: provider.displayName })}
						</Button>
					{/each}
				</form>
			</Card.Footer>
		{/if}
	</Card.Root>
</div>
