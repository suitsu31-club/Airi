<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { IconAlertTriangle, IconHistory, IconSend } from '@tabler/icons-svelte';
	import { can } from '#lib/abilities.js';
	import { formatDate } from '#lib/admin.js';
	import ConfirmForm from '#lib/components/confirm-form.svelte';
	import CopyButton from '#lib/components/copy-button.svelte';
	import Deferred from '#lib/components/deferred.svelte';
	import Pager from '#lib/components/pager.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import * as Breadcrumb from '#lib/components/ui/breadcrumb/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import * as Dialog from '#lib/components/ui/dialog/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import WebhookFormFields from '#lib/components/webhook-form-fields.svelte';
	import WebhookStateBadge from '#lib/components/webhook-state-badge.svelte';
	import { formAction } from '#lib/form-action.js';
	import { m } from '#lib/paraglide/messages.js';
	import { toastResults } from '#lib/toast.svelte.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	type Delivery = Awaited<PageProps['data']['deliveries']>['deliveries'][number];

	const endpoint = $derived(data.endpoint);
	const mayWrite = $derived(can(data.abilities, 'connection.webhooks.write'));
	const rotated = $derived(form?.rotated ?? null);
	const tested = $derived(form?.tested ?? null);
	// Read by a block inside `{#if tested}`, which can re-run once `tested` is null again.
	const testError = $derived(tested?.error ?? null);

	let testing = $state(false);

	// A new secret and a test's outcome stay on the page.
	toastResults(
		() => form,
		(result) => (result.done === 'saved' ? m.webhook_saved() : null)
	);

	function statusLabel(status: Delivery['status']): string {
		switch (status) {
			case 'pending':
				return m.webhook_delivery_pending();
			case 'delivered':
				return m.webhook_delivery_delivered();
			case 'failed':
				return m.webhook_delivery_failed();
			case null:
				return m.webhook_delivery_unknown();
		}
	}

	/** How the receiver answered a delivery's last attempt. */
	function responseText(delivery: Delivery): string {
		if (delivery.responseStatus === null) {
			return delivery.lastAttemptAt === null ? '—' : m.webhook_no_response();
		}
		const status = `HTTP ${delivery.responseStatus}`;
		return delivery.durationMs === null ? status : `${status} · ${m.webhook_duration({ ms: delivery.durationMs })}`;
	}
</script>

{#snippet status(delivery: Delivery)}
	<Badge
		variant={delivery.status === 'delivered' ? 'secondary' : delivery.status === 'failed' ? 'destructive' : 'outline'}
	>
		{statusLabel(delivery.status)}
	</Badge>
{/snippet}

<div class="flex flex-col gap-6">
	<Breadcrumb.Root>
		<Breadcrumb.List>
			<Breadcrumb.Item>
				<Breadcrumb.Link href={resolve('/(admin)/admin/webhooks')}>{m.admin_webhooks()}</Breadcrumb.Link>
			</Breadcrumb.Item>
			<Breadcrumb.Separator />
			<Breadcrumb.Item>
				<Breadcrumb.Page class="max-w-md truncate">{endpoint.url}</Breadcrumb.Page>
			</Breadcrumb.Item>
		</Breadcrumb.List>
	</Breadcrumb.Root>

	<div class="flex flex-wrap items-center gap-3">
		<div class="flex min-w-0 flex-col gap-1">
			<div class="flex flex-wrap items-center gap-3">
				<h1 class="text-2xl font-semibold break-all">{endpoint.url}</h1>
				<WebhookStateBadge enabled={endpoint.enabled} disabledAt={endpoint.disabledAt} />
			</div>
			{#if endpoint.createdAt}
				<p class="text-sm text-muted-foreground">
					{m.webhook_created_on({ date: formatDate(endpoint.createdAt) })}
				</p>
			{/if}
		</div>
		{#if mayWrite}
			<div class="ms-auto flex flex-wrap gap-2">
				<form
					method="POST"
					action={formAction('test')}
					use:enhance={() => {
						testing = true;
						return async ({ update }) => {
							await update();
							testing = false;
						};
					}}
				>
					<Button type="submit" variant="outline" size="sm" disabled={testing}>
						<IconSend data-icon="inline-start" />
						{m.webhook_test()}
					</Button>
				</form>
				<ConfirmForm
					action="?/rotate"
					label={m.webhook_rotate()}
					title={m.webhook_rotate_title()}
					description={m.webhook_rotate_description()}
					variant="outline"
				/>
				<ConfirmForm
					action="?/delete"
					label={m.webhook_delete()}
					title={m.webhook_delete_title()}
					description={m.webhook_delete_description()}
				/>
			</div>
		{/if}
	</div>

	{#if !endpoint.enabled && endpoint.disabledAt !== null}
		<Alert.Root variant="destructive">
			<IconAlertTriangle />
			<Alert.Title>{m.webhook_failing_title({ date: formatDate(endpoint.disabledAt) })}</Alert.Title>
			<Alert.Description>{m.webhook_failing_description()}</Alert.Description>
		</Alert.Root>
	{/if}

	{#if rotated !== null}
		<Alert.Root>
			<Alert.Title>{m.webhook_rotated()}</Alert.Title>
			<Alert.Description class="flex flex-col gap-3">
				<p>{m.webhook_secret_once()}</p>
				<div class="flex w-full gap-2">
					<Input value={rotated.secret} readonly aria-label={m.webhook_secret()} />
					<CopyButton value={rotated.secret} />
				</div>
			</Alert.Description>
		</Alert.Root>
	{/if}

	{#if tested !== null}
		<Alert.Root variant={tested.status === 'delivered' ? 'default' : 'destructive'}>
			<Alert.Title>
				{tested.status === 'delivered' ? m.webhook_test_delivered() : m.webhook_test_failed()}
			</Alert.Title>
			<Alert.Description>
				<p>{responseText(tested)}</p>
				{#if testError}
					<code class="text-xs break-all">{testError}</code>
				{/if}
			</Alert.Description>
		</Alert.Root>
	{/if}

	<Card.Root>
		<Card.Header>
			<Card.Title><h2>{m.webhook_settings()}</h2></Card.Title>
		</Card.Header>
		<Card.Content>
			<form method="POST" action={formAction('update')} use:enhance={() => ({ update }) => update({ reset: false })}>
				<Field.FieldGroup>
					<WebhookFormFields id="endpoint" eventTypes={data.eventTypes} {endpoint} disabled={!mayWrite} />
					{#if mayWrite}
						<Button type="submit" class="self-start">{m.save()}</Button>
					{/if}
				</Field.FieldGroup>
			</form>
		</Card.Content>
	</Card.Root>

	<section class="flex flex-col gap-3">
		<div class="flex flex-col gap-1">
			<h2 class="text-xl font-semibold">{m.webhook_deliveries()}</h2>
			<p class="text-sm text-muted-foreground">{m.webhook_deliveries_hint()}</p>
		</div>
		<Deferred value={data.deliveries}>
			{#snippet children({ deliveries, nextPage })}
				{#if deliveries.length === 0}
					<Empty.Root class="border border-dashed">
						<Empty.Header>
							<Empty.Media variant="icon"><IconHistory /></Empty.Media>
							<Empty.Title>{m.webhook_deliveries_none()}</Empty.Title>
						</Empty.Header>
					</Empty.Root>
				{:else}
					<Table.Root>
						<Table.Header>
							<Table.Row>
								<Table.Head>{m.webhook_delivery_event()}</Table.Head>
								<Table.Head>{m.webhook_delivery_status()}</Table.Head>
								<Table.Head>{m.webhook_delivery_attempts()}</Table.Head>
								<Table.Head>{m.webhook_delivery_response()}</Table.Head>
								<Table.Head>{m.webhook_delivery_last_attempt()}</Table.Head>
								<Table.Head><span class="sr-only">{m.actions()}</span></Table.Head>
							</Table.Row>
						</Table.Header>
						<Table.Body>
							{#each deliveries as delivery (delivery.eventId)}
								<Table.Row>
									<Table.Cell>
										<div class="flex flex-col gap-1">
											<code class="text-xs">{delivery.eventType}</code>
											<span class="text-xs text-muted-foreground">
												{delivery.createdAt ? formatDate(delivery.createdAt) : ''}
											</span>
										</div>
									</Table.Cell>
									<Table.Cell>
										<div class="flex flex-col gap-1">
											<div>{@render status(delivery)}</div>
											{#if delivery.nextAttemptAt}
												<span class="text-xs text-muted-foreground">
													{m.webhook_delivery_next({ date: formatDate(delivery.nextAttemptAt) })}
												</span>
											{/if}
										</div>
									</Table.Cell>
									<Table.Cell>{delivery.attempts}</Table.Cell>
									<Table.Cell class="max-w-xs">
										<div class="flex flex-col gap-1">
											<span>{responseText(delivery)}</span>
											{#if delivery.error}
												<span class="truncate text-xs text-muted-foreground" title={delivery.error}>
													{delivery.error}
												</span>
											{/if}
										</div>
									</Table.Cell>
									<Table.Cell class="text-muted-foreground">
										{delivery.lastAttemptAt ? formatDate(delivery.lastAttemptAt) : '—'}
									</Table.Cell>
									<Table.Cell>
										<div class="flex justify-end">
											<Dialog.Root>
												<Dialog.Trigger>
													{#snippet child({ props })}
														<Button {...props} variant="outline" size="sm">{m.webhook_delivery_view()}</Button>
													{/snippet}
												</Dialog.Trigger>
												<Dialog.Content class="sm:max-w-2xl">
													<Dialog.Header>
														<Dialog.Title><code>{delivery.eventType}</code></Dialog.Title>
														<Dialog.Description>{m.webhook_delivery_view_description()}</Dialog.Description>
													</Dialog.Header>
													<dl class="grid grid-cols-[max-content_1fr] gap-x-6 gap-y-2 text-sm">
														<dt class="text-muted-foreground">{m.webhook_delivery_event_id()}</dt>
														<dd><code class="text-xs break-all">{delivery.eventId}</code></dd>
														<dt class="text-muted-foreground">{m.webhook_delivery_status()}</dt>
														<dd>{@render status(delivery)}</dd>
														<dt class="text-muted-foreground">{m.webhook_delivery_response()}</dt>
														<dd>{responseText(delivery)}</dd>
														{#if delivery.error}
															<dt class="text-muted-foreground">{m.webhook_delivery_error()}</dt>
															<dd class="break-all">{delivery.error}</dd>
														{/if}
													</dl>
													<pre
														class="max-h-80 overflow-auto rounded-md bg-muted p-3 text-xs break-all whitespace-pre-wrap">{delivery.payload}</pre>
													<div><CopyButton value={delivery.payload} /></div>
												</Dialog.Content>
											</Dialog.Root>
										</div>
									</Table.Cell>
								</Table.Row>
							{/each}
						</Table.Body>
					</Table.Root>
				{/if}
				<Pager next={nextPage} />
			{/snippet}
		</Deferred>
	</section>
</div>
