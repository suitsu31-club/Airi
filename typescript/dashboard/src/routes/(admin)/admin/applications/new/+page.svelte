<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import type { SamlFormValues } from '#lib/applications.js';
	import ApplicationFormFields from '#lib/components/application-form-fields.svelte';
	import CopyButton from '#lib/components/copy-button.svelte';
	import FormDialog from '#lib/components/form-dialog.svelte';
	import ForwardAuthEndpoints from '#lib/components/forward-auth-endpoints.svelte';
	import SamlIdpEndpoints from '#lib/components/saml-idp-endpoints.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import * as Breadcrumb from '#lib/components/ui/breadcrumb/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import { Textarea } from '#lib/components/ui/textarea/index.js';
	import { formAction } from '#lib/form-action.js';
	import { m } from '#lib/paraglide/messages.js';
	import { toastResults } from '#lib/toast.svelte.js';
	import type { PageProps } from './$types';

	let { form }: PageProps = $props();

	const created = $derived(form?.created ?? null);

	/** The SAML settings last read from SP metadata; kept when the form is refused. */
	let imported = $state<SamlFormValues | null>(null);
	$effect(() => {
		if (form?.imported) imported = form.imported;
	});

	// What was created stays on the page: its secret is shown only once.
	toastResults(
		() => form,
		() => null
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
				<Breadcrumb.Page>{m.applications_new()}</Breadcrumb.Page>
			</Breadcrumb.Item>
		</Breadcrumb.List>
	</Breadcrumb.Root>

	<h1 class="text-2xl font-semibold">{m.applications_new()}</h1>

	{#if created !== null}
		<Card.Root>
			<Card.Header>
				<Card.Title><h2>{m.application_created()}</h2></Card.Title>
				<Card.Description>
					{created.protocol === 'proxy'
						? m.application_created_proxy_description()
						: created.protocol === 'saml'
							? m.application_created_saml_description()
							: m.application_created_description()}
				</Card.Description>
			</Card.Header>
			<Card.Content>
				<Field.FieldGroup>
					{#if created.protocol === 'proxy'}
						<Field.Field>
							<Field.FieldLabel>{m.application_hosts()}</Field.FieldLabel>
							<ul class="flex flex-col gap-1 font-mono text-sm">
								{#each created.hosts as host (host)}
									<li>{host}</li>
								{/each}
							</ul>
						</Field.Field>
						<ForwardAuthEndpoints
							id="created"
							endpoint={created.forwardAuthEndpoint}
							nginxEndpoint={created.forwardAuthNginxEndpoint}
						/>
					{:else if created.protocol === 'saml'}
						<Field.Field>
							<Field.FieldLabel for="created-entity-id">{m.application_saml_entity_id()}</Field.FieldLabel>
							<Input id="created-entity-id" value={created.entityId} readonly />
						</Field.Field>
						<SamlIdpEndpoints
							id="created"
							entityId={created.idpEntityId}
							metadataUrl={created.idpMetadataUrl}
							ssoUrl={created.idpSsoUrl}
							sloUrl={created.idpSloUrl}
						/>
					{:else}
						<Field.Field>
							<Field.FieldLabel for="created-client-id">{m.application_client_id()}</Field.FieldLabel>
							<div class="flex w-full gap-2">
								<Input id="created-client-id" value={created.clientId} readonly />
								<CopyButton value={created.clientId} />
							</div>
						</Field.Field>
						{#if created.clientSecret !== null}
							<Field.Field>
								<Field.FieldLabel for="created-client-secret">{m.application_client_secret()}</Field.FieldLabel>
								<div class="flex w-full gap-2">
									<Input id="created-client-secret" value={created.clientSecret} readonly />
									<CopyButton value={created.clientSecret} />
								</div>
								<Field.FieldDescription>{m.application_secret_once()}</Field.FieldDescription>
							</Field.Field>
						{/if}
						<Field.Field>
							<Field.FieldLabel for="created-discovery-url">{m.application_discovery_url()}</Field.FieldLabel>
							<div class="flex w-full gap-2">
								<Input id="created-discovery-url" value={created.discoveryUrl} readonly />
								<CopyButton value={created.discoveryUrl} />
							</div>
						</Field.Field>
						<Field.Field>
							<Field.FieldLabel>{m.application_sample()}</Field.FieldLabel>
							<pre class="overflow-x-auto rounded-md bg-muted p-3 text-xs">{created.sample}</pre>
							<div><CopyButton value={created.sample} /></div>
						</Field.Field>
					{/if}
					<Alert.Root>
						<Alert.Description>{m.application_created_access()}</Alert.Description>
					</Alert.Root>
					<div class="flex flex-wrap gap-2">
						<Button href={resolve('/(admin)/admin/applications/[id]', { id: created.id })}>
							{m.application_open()}
						</Button>
						<Button href={resolve('/(admin)/admin/access/[id]', { id: created.id })} variant="outline">
							{m.application_access()}
						</Button>
					</div>
				</Field.FieldGroup>
			</Card.Content>
		</Card.Root>
	{:else}
		<div>
			<FormDialog
				action="?/import"
				label={m.application_saml_import()}
				title={m.application_saml_import()}
				description={m.application_saml_import_description()}
				submit={m.application_saml_import_submit()}
			>
				<Field.Field>
					<Field.FieldLabel for="saml-metadata">{m.application_saml_metadata_xml()}</Field.FieldLabel>
					<Textarea id="saml-metadata" name="metadata" rows={12} class="max-h-72 font-mono text-xs" required />
				</Field.Field>
			</FormDialog>
		</div>
		<form method="POST" action={formAction('create')} use:enhance={() => ({ update }) => update({ reset: false })}>
			<Field.FieldGroup>
				<ApplicationFormFields {imported} />
				<Button type="submit" class="self-start">{m.applications_create()}</Button>
			</Field.FieldGroup>
		</form>
	{/if}
</div>
