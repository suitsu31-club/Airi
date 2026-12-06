<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { IconKey } from '@tabler/icons-svelte';
	import { can } from '#lib/abilities.js';
	import { formatDate } from '#lib/admin.js';
	import type { SamlFormValues } from '#lib/applications.js';
	import ApplicationFormFields from '#lib/components/application-form-fields.svelte';
	import ConfirmForm from '#lib/components/confirm-form.svelte';
	import CopyButton from '#lib/components/copy-button.svelte';
	import FormDialog from '#lib/components/form-dialog.svelte';
	import ForwardAuthEndpoints from '#lib/components/forward-auth-endpoints.svelte';
	import SamlIdpEndpoints from '#lib/components/saml-idp-endpoints.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import * as Breadcrumb from '#lib/components/ui/breadcrumb/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import * as NativeSelect from '#lib/components/ui/native-select/index.js';
	import { Textarea } from '#lib/components/ui/textarea/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { formAction } from '#lib/form-action.js';
	import { m } from '#lib/paraglide/messages.js';
	import { toastResults } from '#lib/toast.svelte.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const application = $derived(data.application);
	const mayWrite = $derived(can(data.abilities, 'connection.applications.write'));
	const rotated = $derived(form?.rotated ?? null);

	/** The SAML settings last read from SP metadata, until the form is saved; kept when it is refused. */
	let imported = $state<SamlFormValues | null>(null);
	$effect(() => {
		if (form?.imported) imported = form.imported;
		else if (form?.done === 'saved') imported = null;
	});

	toastResults(
		() => form,
		(result) => (result.done === 'saved' ? m.application_saved() : null)
	);
</script>

<div class="flex flex-col gap-6">
	<Breadcrumb.Root>
		<Breadcrumb.List>
			<Breadcrumb.Item>
				<Breadcrumb.Link href={resolve('/(admin)/admin/applications')}>{m.admin_applications()}</Breadcrumb.Link>
			</Breadcrumb.Item>
			<Breadcrumb.Separator />
			<Breadcrumb.Item>
				<Breadcrumb.Page>{application.name}</Breadcrumb.Page>
			</Breadcrumb.Item>
		</Breadcrumb.List>
	</Breadcrumb.Root>

	<div class="flex flex-wrap items-center gap-3">
		<div class="flex flex-col gap-1">
			<h1 class="text-2xl font-semibold">{application.name}</h1>
			{#if application.createdAt}
				<p class="text-sm text-muted-foreground">
					{m.application_created_on({ date: formatDate(application.createdAt) })}
				</p>
			{/if}
		</div>
		<div class="ms-auto flex gap-2">
			<Button href={resolve('/(admin)/admin/access/[id]', { id: application.id })} variant="outline" size="sm">
				{m.application_access()}
			</Button>
			{#if mayWrite}
				<ConfirmForm
					action="?/delete"
					label={m.application_delete()}
					title={m.application_delete_title({ application: application.name })}
					description={m.application_delete_description()}
				/>
			{/if}
		</div>
	</div>

	{#if rotated !== null}
		<Alert.Root>
			<Alert.Title>{m.application_rotated()}</Alert.Title>
			<Alert.Description class="flex flex-col gap-3">
				<p>{m.application_secret_once()}</p>
				<div class="flex w-full gap-2">
					<Input value={rotated.value} readonly aria-label={m.application_client_secret()} />
					<CopyButton value={rotated.value} />
				</div>
			</Alert.Description>
		</Alert.Root>
	{/if}

	<Card.Root>
		<Card.Header>
			<Card.Title><h2>{m.application_connect()}</h2></Card.Title>
			<Card.Description>
				{application.protocol === 'proxy'
					? m.application_connect_proxy_description()
					: application.protocol === 'saml'
						? m.application_connect_saml_description()
						: m.application_connect_description()}
			</Card.Description>
		</Card.Header>
		<Card.Content>
			<Field.FieldGroup>
				{#if application.protocol === 'proxy'}
					<ForwardAuthEndpoints
						id="application"
						endpoint={data.forwardAuthEndpoint}
						nginxEndpoint={data.forwardAuthNginxEndpoint}
					/>
				{:else if application.protocol === 'saml'}
					<SamlIdpEndpoints
						id="application"
						entityId={data.samlEntityId}
						metadataUrl={data.samlMetadataUrl}
						ssoUrl={data.samlSsoUrl}
						sloUrl={data.samlSloUrl}
					/>
				{:else if data.sample !== null}
					<Field.Field>
						<Field.FieldLabel for="client-id">{m.application_client_id()}</Field.FieldLabel>
						<div class="flex w-full gap-2">
							<Input id="client-id" value={application.clientId} readonly />
							<CopyButton value={application.clientId} />
						</div>
					</Field.Field>
					<Field.Field>
						<Field.FieldLabel for="discovery-url">{m.application_discovery_url()}</Field.FieldLabel>
						<div class="flex w-full gap-2">
							<Input id="discovery-url" value={data.discoveryUrl} readonly />
							<CopyButton value={data.discoveryUrl} />
						</div>
					</Field.Field>
					<Field.Field>
						<Field.FieldLabel>{m.application_sample()}</Field.FieldLabel>
						<pre class="overflow-x-auto rounded-md bg-muted p-3 text-xs">{data.sample}</pre>
						<div><CopyButton value={data.sample} /></div>
					</Field.Field>
				{/if}
			</Field.FieldGroup>
		</Card.Content>
	</Card.Root>

	{#if application.confidential}
		<Card.Root>
			<Card.Header>
				<Card.Title><h2>{m.application_secrets()}</h2></Card.Title>
				<Card.Description>{m.application_secrets_description()}</Card.Description>
				{#if mayWrite}
					<Card.Action>
						<FormDialog
							action="?/rotate"
							label={m.application_rotate()}
							title={m.application_rotate_title({ application: application.name })}
							description={m.application_rotate_description()}
							submit={m.application_rotate()}
						>
							<Field.Field>
								<Field.FieldLabel for="overlap-secs">{m.application_overlap()}</Field.FieldLabel>
								<NativeSelect.Root id="overlap-secs" name="overlap_secs" value="86400">
									<NativeSelect.Option value="0">{m.application_overlap_none()}</NativeSelect.Option>
									<NativeSelect.Option value="3600">{m.application_overlap_hour()}</NativeSelect.Option>
									<NativeSelect.Option value="86400">{m.application_overlap_day()}</NativeSelect.Option>
									<NativeSelect.Option value="604800">{m.application_overlap_week()}</NativeSelect.Option>
								</NativeSelect.Root>
							</Field.Field>
						</FormDialog>
					</Card.Action>
				{/if}
			</Card.Header>
			<Card.Content>
				{#if application.secrets.length === 0}
					<Empty.Root>
						<Empty.Header>
							<Empty.Media variant="icon"><IconKey /></Empty.Media>
							<Empty.Title>{m.application_secrets_none()}</Empty.Title>
						</Empty.Header>
					</Empty.Root>
				{:else}
					<Table.Root>
						<Table.Header>
							<Table.Row>
								<Table.Head>{m.created_at()}</Table.Head>
								<Table.Head>{m.application_secret_expires()}</Table.Head>
							</Table.Row>
						</Table.Header>
						<Table.Body>
							{#each application.secrets as secret (secret.id)}
								<Table.Row>
									<Table.Cell>{secret.createdAt ? formatDate(secret.createdAt) : ''}</Table.Cell>
									<Table.Cell class="text-muted-foreground">
										{secret.expiresAt ? formatDate(secret.expiresAt) : m.application_secret_no_expiry()}
									</Table.Cell>
								</Table.Row>
							{/each}
						</Table.Body>
					</Table.Root>
				{/if}
			</Card.Content>
		</Card.Root>
	{/if}

	<Card.Root>
		<Card.Header>
			<Card.Title><h2>{m.application_settings()}</h2></Card.Title>
			{#if application.protocol === 'saml' && mayWrite}
				<Card.Action>
					<FormDialog
						action="?/import"
						label={m.application_saml_import()}
						title={m.application_saml_import()}
						description={m.application_saml_import_description()}
						submit={m.application_saml_import_submit()}
					>
						<Field.Field>
							<Field.FieldLabel for="saml-metadata">{m.application_saml_metadata_xml()}</Field.FieldLabel>
							<Textarea
								id="saml-metadata"
								name="metadata"
								rows={12}
								class="max-h-72 font-mono text-xs"
								required
							/>
						</Field.Field>
					</FormDialog>
				</Card.Action>
			{/if}
		</Card.Header>
		<Card.Content>
			<form method="POST" action={formAction('update')} use:enhance={() => ({ update }) => update({ reset: false })}>
				<Field.FieldGroup>
					<ApplicationFormFields application={application.values} disabled={!mayWrite} {imported} />
					{#if mayWrite}
						<Button type="submit" class="self-start">{m.save()}</Button>
					{/if}
				</Field.FieldGroup>
			</form>
		</Card.Content>
	</Card.Root>
</div>
