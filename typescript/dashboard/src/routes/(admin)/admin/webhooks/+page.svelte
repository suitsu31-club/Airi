<script lang="ts">
	import { resolve } from '$app/paths';
	import { IconWebhook } from '@tabler/icons-svelte';
	import { can } from '#lib/abilities.js';
	import { formatDate } from '#lib/admin.js';
	import CopyButton from '#lib/components/copy-button.svelte';
	import Deferred from '#lib/components/deferred.svelte';
	import FormDialog from '#lib/components/form-dialog.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import WebhookFormFields from '#lib/components/webhook-form-fields.svelte';
	import WebhookStateBadge from '#lib/components/webhook-state-badge.svelte';
	import { m } from '#lib/paraglide/messages.js';
	import { toastResults } from '#lib/toast.svelte.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const created = $derived(form?.created ?? null);

	// A new endpoint's secret stays on the page: it is shown only once.
	toastResults(
		() => form,
		() => null
	);
</script>

<div class="flex flex-col gap-6">
	<div class="flex flex-wrap items-center gap-3">
		<div class="flex flex-col gap-1">
			<h1 class="text-2xl font-semibold">{m.admin_webhooks()}</h1>
			<p class="text-muted-foreground">{m.webhooks_description()}</p>
		</div>
		{#if can(data.abilities, 'connection.webhooks.write')}
			<div class="ms-auto">
				<FormDialog
					action="?/create"
					label={m.webhooks_create()}
					title={m.webhooks_create()}
					description={m.webhooks_create_description()}
					submit={m.webhooks_create_submit()}
					variant="default"
					size="default"
				>
					<WebhookFormFields id="create" eventTypes={data.eventTypes} />
				</FormDialog>
			</div>
		{/if}
	</div>

	{#if created !== null}
		<Alert.Root>
			<Alert.Title>{m.webhooks_created({ url: created.url })}</Alert.Title>
			<Alert.Description class="flex flex-col gap-3">
				<p>{m.webhook_secret_once()}</p>
				<div class="flex w-full gap-2">
					<Input value={created.secret} readonly aria-label={m.webhook_secret()} />
					<CopyButton value={created.secret} />
				</div>
				<div>
					<Button href={resolve('/(admin)/admin/webhooks/[id]', { id: created.id })} variant="outline" size="sm">
						{m.webhooks_open()}
					</Button>
				</div>
			</Alert.Description>
		</Alert.Root>
	{/if}

	<Deferred value={data.endpoints}>
		{#snippet children(endpoints)}
			{#if endpoints.length === 0}
				<Empty.Root class="border border-dashed">
					<Empty.Header>
						<Empty.Media variant="icon"><IconWebhook /></Empty.Media>
						<Empty.Title>{m.webhooks_none()}</Empty.Title>
					</Empty.Header>
				</Empty.Root>
			{:else}
				<Table.Root>
					<Table.Header>
						<Table.Row>
							<Table.Head>{m.webhook_url()}</Table.Head>
							<Table.Head>{m.webhook_event_types()}</Table.Head>
							<Table.Head>{m.webhook_state()}</Table.Head>
							<Table.Head>{m.created_at()}</Table.Head>
						</Table.Row>
					</Table.Header>
					<Table.Body>
						{#each endpoints as endpoint (endpoint.id)}
							<Table.Row>
								<Table.Cell class="max-w-sm">
									<a
										href={resolve('/(admin)/admin/webhooks/[id]', { id: endpoint.id })}
										class="block truncate font-medium underline-offset-4 hover:underline"
									>
										{endpoint.url}
									</a>
								</Table.Cell>
								<Table.Cell>
									<div class="flex flex-wrap gap-1">
										{#each endpoint.eventTypes as type (type)}
											<Badge variant="outline"><code>{type}</code></Badge>
										{/each}
									</div>
								</Table.Cell>
								<Table.Cell>
									<WebhookStateBadge enabled={endpoint.enabled} disabledAt={endpoint.disabledAt} />
								</Table.Cell>
								<Table.Cell class="text-muted-foreground">
									{endpoint.createdAt ? formatDate(endpoint.createdAt) : ''}
								</Table.Cell>
							</Table.Row>
						{/each}
					</Table.Body>
				</Table.Root>
			{/if}
		{/snippet}
	</Deferred>
</div>
