<script lang="ts">
	import { enhance } from '$app/forms';
	import { IconMail } from '@tabler/icons-svelte';
	import { can } from '#lib/abilities.js';
	import ConfirmForm from '#lib/components/confirm-form.svelte';
	import Deferred from '#lib/components/deferred.svelte';
	import FormDialog from '#lib/components/form-dialog.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import { Checkbox } from '#lib/components/ui/checkbox/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import * as NativeSelect from '#lib/components/ui/native-select/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { formAction } from '#lib/form-action.js';
	import { m } from '#lib/paraglide/messages.js';
	import { toastResults } from '#lib/toast.svelte.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const mayWrite = $derived(can(data.abilities, 'notification.mail.write'));
	const tested = $derived(form?.tested ?? null);

	type Sender = Awaited<typeof data.senders>[number];

	const DONE = {
		saved: m.mail_saved,
		created: m.mail_sender_created,
		updated: m.mail_sender_updated,
		enabled: m.mail_sender_enabled_done,
		disabled: m.mail_sender_disabled_done,
		login: m.mail_sender_login_done
	};
	const TLS = {
		starttls: m.mail_tls_starttls,
		implicit_tls: m.mail_tls_implicit,
		plaintext: m.mail_tls_plaintext
	};

	// A test's result stays on the page: the relay's reply is for reading.
	toastResults(
		() => form,
		(result) => (result.done === undefined ? null : DONE[result.done]())
	);
</script>

{#snippet senderFields(id: string, sender?: Sender)}
	<Field.Field>
		<Field.FieldLabel for="{id}-name">{m.mail_sender_name()}</Field.FieldLabel>
		<Input id="{id}-name" name="name" value={sender?.name ?? ''} autocomplete="off" required />
	</Field.Field>
	<Field.Field>
		<Field.FieldLabel for="{id}-address">{m.mail_sender_address()}</Field.FieldLabel>
		<Input id="{id}-address" name="address" type="email" value={sender?.address ?? ''} autocomplete="off" required />
	</Field.Field>
	<div class="grid grid-cols-[1fr_8rem] gap-3">
		<Field.Field>
			<Field.FieldLabel for="{id}-host">{m.mail_sender_host()}</Field.FieldLabel>
			<Input id="{id}-host" name="host" value={sender?.host ?? ''} autocomplete="off" spellcheck="false" required />
		</Field.Field>
		<Field.Field>
			<Field.FieldLabel for="{id}-port">{m.mail_sender_port()}</Field.FieldLabel>
			<Input id="{id}-port" name="port" type="number" min="1" max="65535" step="1" value={sender?.port ?? 587} required />
		</Field.Field>
	</div>
	<Field.Field>
		<Field.FieldLabel for="{id}-tls">{m.mail_sender_tls()}</Field.FieldLabel>
		<NativeSelect.Root id="{id}-tls" name="tls_mode" value={sender?.tlsMode ?? 'starttls'}>
			<NativeSelect.Option value="starttls">{m.mail_tls_starttls()}</NativeSelect.Option>
			<NativeSelect.Option value="implicit_tls">{m.mail_tls_implicit()}</NativeSelect.Option>
			<NativeSelect.Option value="plaintext">{m.mail_tls_plaintext()}</NativeSelect.Option>
		</NativeSelect.Root>
	</Field.Field>
	<Field.Field>
		<Field.FieldLabel for="{id}-remark">{m.mail_sender_remark()}</Field.FieldLabel>
		<Input id="{id}-remark" name="remark" value={sender?.remark ?? ''} autocomplete="off" />
	</Field.Field>
{/snippet}

{#snippet loginFields(id: string, required: boolean)}
	<Field.Field>
		<Field.FieldLabel for="{id}-username">{m.mail_sender_username()}</Field.FieldLabel>
		<Input id="{id}-username" name="username" autocomplete="off" autocapitalize="none" spellcheck="false" {required} />
	</Field.Field>
	<Field.Field>
		<Field.FieldLabel for="{id}-password">{m.mail_sender_password()}</Field.FieldLabel>
		<Input id="{id}-password" name="password" type="password" autocomplete="new-password" />
	</Field.Field>
{/snippet}

<div class="flex flex-col gap-8">
	<h1 class="text-2xl font-semibold">{m.admin_mail()}</h1>

	{#if !data.settings.secretKeySet}
		<Alert.Root variant="destructive"><Alert.Description>{m.error_no_login_key()}</Alert.Description></Alert.Root>
	{/if}
	{#if tested !== null}
		<Alert.Root variant={tested.accepted ? 'default' : 'destructive'}>
			<Alert.Title>{tested.accepted ? m.mail_test_accepted() : m.mail_test_refused()}</Alert.Title>
			{#if tested.reply}
				<Alert.Description><code class="text-xs break-all">{tested.reply}</code></Alert.Description>
			{/if}
		</Alert.Root>
	{/if}

	<Card.Root>
		<Card.Header>
			<Card.Title><h2>{m.mail_settings()}</h2></Card.Title>
		</Card.Header>
		<Card.Content>
			<Deferred value={data.senders} rows={2}>
				{#snippet children(senders)}
					<form
						method="POST"
						action={formAction('settings')}
						use:enhance={() => ({ update }) => update({ reset: false })}
					>
						<Field.FieldGroup>
							<Field.Field>
								<Field.FieldLabel for="mode">{m.mail_mode()}</Field.FieldLabel>
								<NativeSelect.Root id="mode" name="mode" value={data.settings.mode ?? ''} disabled={!mayWrite}>
									<NativeSelect.Option value="mocked">{m.mail_mode_mocked()}</NativeSelect.Option>
									<NativeSelect.Option value="smtp">{m.mail_mode_smtp()}</NativeSelect.Option>
								</NativeSelect.Root>
								<Field.FieldDescription>{m.mail_mode_hint()}</Field.FieldDescription>
							</Field.Field>
							<Field.Field>
								<Field.FieldLabel for="notice_sender">{m.mail_notice_sender()}</Field.FieldLabel>
								<NativeSelect.Root
									id="notice_sender"
									name="notice_sender"
									value={data.settings.noticeSender ?? ''}
									disabled={!mayWrite}
								>
									<NativeSelect.Option value="">{m.mail_notice_sender_none()}</NativeSelect.Option>
									{#each senders.filter(({ enabled }) => enabled) as sender (sender.id)}
										<NativeSelect.Option value={sender.name}>{sender.name}</NativeSelect.Option>
									{/each}
								</NativeSelect.Root>
								<Field.FieldDescription>{m.mail_notice_sender_hint()}</Field.FieldDescription>
							</Field.Field>
							{#if mayWrite}
								<Button type="submit" class="self-start">{m.save()}</Button>
							{/if}
						</Field.FieldGroup>
					</form>
				{/snippet}
			</Deferred>
		</Card.Content>
	</Card.Root>

	<section class="flex flex-col gap-3">
		<div class="flex items-center gap-3">
			<h2 class="text-xl font-semibold">{m.mail_senders()}</h2>
			{#if mayWrite}
				<div class="ms-auto">
					<FormDialog
						action="?/create"
						label={m.mail_sender_create()}
						title={m.mail_sender_create()}
						submit={m.mail_sender_create()}
						variant="default"
					>
						{@render senderFields('create')}
						{@render loginFields('create', false)}
						<Field.FieldDescription>{m.mail_sender_login_hint()}</Field.FieldDescription>
						<Field.Field orientation="horizontal">
							<Checkbox id="create-enabled" name="enabled" checked />
							<Field.FieldLabel for="create-enabled">{m.mail_sender_enabled()}</Field.FieldLabel>
						</Field.Field>
					</FormDialog>
				</div>
			{/if}
		</div>

		<Deferred value={data.senders}>
			{#snippet children(senders)}
				{#if senders.length === 0}
					<Empty.Root class="border border-dashed">
						<Empty.Header>
							<Empty.Media variant="icon"><IconMail /></Empty.Media>
							<Empty.Title>{m.mail_senders_none()}</Empty.Title>
						</Empty.Header>
					</Empty.Root>
				{:else}
					<Table.Root>
						<Table.Header>
							<Table.Row>
								<Table.Head>{m.mail_sender_name()}</Table.Head>
								<Table.Head>{m.mail_sender_address()}</Table.Head>
								<Table.Head>{m.mail_sender_server()}</Table.Head>
								<Table.Head>{m.mail_sender_remark()}</Table.Head>
								<Table.Head><span class="sr-only">{m.members_state()}</span></Table.Head>
								{#if mayWrite}<Table.Head><span class="sr-only">{m.actions()}</span></Table.Head>{/if}
							</Table.Row>
						</Table.Header>
						<Table.Body>
							{#each senders as sender (sender.id)}
								{@const fields = { id: sender.id }}
								<Table.Row>
									<Table.Cell class="font-medium">{sender.name}</Table.Cell>
									<Table.Cell>{sender.address}</Table.Cell>
									<Table.Cell class="text-muted-foreground">
										{sender.host}:{sender.port}
										{#if sender.tlsMode !== null}· {TLS[sender.tlsMode]()}{/if}
									</Table.Cell>
									<Table.Cell class="text-muted-foreground">{sender.remark}</Table.Cell>
									<Table.Cell>
										<div class="flex flex-wrap gap-1">
											<Badge variant={sender.enabled ? 'default' : 'outline'}>
												{sender.enabled ? m.mail_sender_enabled() : m.mail_sender_disabled()}
											</Badge>
											{#if sender.hasLogin}<Badge variant="secondary">{m.mail_sender_has_login()}</Badge>{/if}
											{#if sender.sendsNotices}<Badge variant="secondary">{m.mail_sender_notices()}</Badge>{/if}
										</div>
									</Table.Cell>
									{#if mayWrite}
										<Table.Cell>
											<div class="flex flex-wrap justify-end gap-2">
												<FormDialog
													action="?/update"
													label={m.mail_sender_edit()}
													title={m.mail_sender_edit_title({ name: sender.name })}
													submit={m.save()}
													{fields}
												>
													{@render senderFields(`edit-${sender.id}`, sender)}
												</FormDialog>
												<FormDialog
													action="?/login"
													label={m.mail_sender_set_login()}
													title={m.mail_sender_set_login_title({ name: sender.name })}
													submit={m.save()}
													{fields}
												>
													{@render loginFields(`login-${sender.id}`, true)}
												</FormDialog>
												{#if sender.hasLogin}
													<ConfirmForm
														action="?/login"
														label={m.mail_sender_remove_login()}
														title={m.mail_sender_remove_login_title({ name: sender.name })}
														description={m.mail_sender_remove_login_description()}
														{fields}
													/>
												{/if}
												<FormDialog
													action="?/test"
													label={m.mail_sender_test()}
													title={m.mail_sender_test_title({ name: sender.name })}
													description={m.mail_sender_test_description()}
													submit={m.mail_sender_test_send()}
													{fields}
												>
													<Field.Field>
														<Field.FieldLabel for="test-{sender.id}">{m.mail_sender_test_to()}</Field.FieldLabel>
														<Input id="test-{sender.id}" name="to_address" type="email" autocomplete="off" required />
													</Field.Field>
												</FormDialog>
												{#if sender.enabled}
													<ConfirmForm
														action="?/enable"
														label={m.mail_sender_disable()}
														title={m.mail_sender_disable_title({ name: sender.name })}
														description={m.mail_sender_disable_description()}
														fields={{ id: sender.id, enabled: 'false' }}
													/>
												{:else}
													<ConfirmForm
														action="?/enable"
														label={m.mail_sender_enable()}
														title={m.mail_sender_enable_title({ name: sender.name })}
														description={m.mail_sender_enable_description()}
														fields={{ id: sender.id, enabled: 'true' }}
														variant="outline"
													/>
												{/if}
											</div>
										</Table.Cell>
									{/if}
								</Table.Row>
							{/each}
						</Table.Body>
					</Table.Root>
				{/if}
			{/snippet}
		</Deferred>
	</section>
</div>
