<script lang="ts">
	import { resolve } from '$app/paths';
	import { IconPlug, IconPlus } from '@tabler/icons-svelte';
	import { can } from '#lib/abilities.js';
	import { formatDate } from '#lib/admin.js';
	import Deferred from '#lib/components/deferred.svelte';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<div class="flex flex-col gap-6">
	<div class="flex flex-wrap items-center gap-3">
		<div class="flex flex-col gap-1">
			<h1 class="text-2xl font-semibold">{m.admin_applications()}</h1>
			<p class="text-muted-foreground">{m.applications_description()}</p>
		</div>
		{#if can(data.abilities, 'connection.applications.write')}
			<Button href={resolve('/(admin)/admin/applications/new')} class="ms-auto">
				<IconPlus data-icon="inline-start" />
				{m.applications_new()}
			</Button>
		{/if}
	</div>

	<Deferred value={data.applications}>
		{#snippet children(applications)}
			{#if applications.length === 0}
				<Empty.Root class="border border-dashed">
					<Empty.Header>
						<Empty.Media variant="icon"><IconPlug /></Empty.Media>
						<Empty.Title>{m.applications_none()}</Empty.Title>
					</Empty.Header>
				</Empty.Root>
			{:else}
				<Table.Root>
					<Table.Header>
						<Table.Row>
							<Table.Head>{m.application_name()}</Table.Head>
							<Table.Head>{m.application_protocol()}</Table.Head>
							<Table.Head>{m.applications_details()}</Table.Head>
							<Table.Head>{m.created_at()}</Table.Head>
						</Table.Row>
					</Table.Header>
					<Table.Body>
						{#each applications as application (application.id)}
							<Table.Row>
								<Table.Cell>
									<a
										href={resolve('/(admin)/admin/applications/[id]', { id: application.id })}
										class="font-medium underline-offset-4 hover:underline"
									>
										{application.name}
									</a>
								</Table.Cell>
								<Table.Cell>
									<div class="flex flex-wrap gap-1">
										<Badge variant="secondary">
											{application.protocol === 'proxy'
												? m.application_protocol_proxy()
												: application.protocol === 'saml'
													? m.application_protocol_saml()
													: m.application_protocol_oidc()}
										</Badge>
										{#if application.protocol === 'oidc'}
											<Badge variant="outline">
												{application.clientType === 'public'
													? m.application_client_public()
													: m.application_client_confidential()}
											</Badge>
										{/if}
									</div>
								</Table.Cell>
								<Table.Cell class="text-muted-foreground">
									{#if application.protocol === 'proxy'}
										<span class="font-mono text-xs">{application.hosts.join(', ')}</span>
									{:else if application.protocol === 'saml'}
										<span class="font-mono text-xs">{application.entityId}</span>
									{:else}
										{m.applications_redirect_uri_count({ count: application.redirectUris })}
									{/if}
								</Table.Cell>
								<Table.Cell class="text-muted-foreground">
									{application.createdAt ? formatDate(application.createdAt) : ''}
								</Table.Cell>
							</Table.Row>
						{/each}
					</Table.Body>
				</Table.Root>
			{/if}
		{/snippet}
	</Deferred>
</div>
