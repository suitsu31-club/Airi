<script lang="ts">
	import { IconApps, IconExternalLink } from '@tabler/icons-svelte';
	import { formatDate } from '#lib/admin.js';
	import ConfirmForm from '#lib/components/confirm-form.svelte';
	import FormAlert from '#lib/components/form-alert.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const done = $derived(form && 'done' in form ? form.done : null);
</script>

<div class="flex flex-col gap-8">
	<h1 class="text-2xl font-semibold">{m.apps_title()}</h1>
	<FormAlert {form} />
	{#if done === 'revoked'}
		<Alert.Root><Alert.Description>{m.apps_revoked()}</Alert.Description></Alert.Root>
	{/if}

	<section class="flex flex-col gap-4">
		{#if data.applications.length === 0}
			<Empty.Root>
				<Empty.Header>
					<Empty.Media variant="icon"><IconApps /></Empty.Media>
					<Empty.Title>{m.apps_none()}</Empty.Title>
				</Empty.Header>
			</Empty.Root>
		{:else}
			<div class="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
				{#each data.applications as application (application.id)}
					<Card.Root>
						<Card.Header>
							<Card.Title><h2>{application.name}</h2></Card.Title>
						</Card.Header>
						{#if application.launchUrl !== null}
							<Card.Footer>
								<Button href={application.launchUrl} target="_blank" rel="noopener noreferrer" variant="outline">
									{m.apps_open()}
									<IconExternalLink data-icon="inline-end" />
								</Button>
							</Card.Footer>
						{/if}
					</Card.Root>
				{/each}
			</div>
		{/if}
	</section>

	<section class="flex flex-col gap-4">
		<div class="flex flex-col gap-1">
			<h2 class="text-xl font-semibold">{m.apps_consents()}</h2>
			<p class="text-sm text-muted-foreground">{m.apps_consents_hint()}</p>
		</div>
		{#if data.consents.length === 0}
			<p class="text-muted-foreground">{m.apps_consents_none()}</p>
		{:else}
			<Table.Root>
				<Table.Header>
					<Table.Row>
						<Table.Head>{m.apps_application()}</Table.Head>
						<Table.Head>{m.apps_scopes()}</Table.Head>
						<Table.Head>{m.apps_granted()}</Table.Head>
						<Table.Head><span class="sr-only">{m.actions()}</span></Table.Head>
					</Table.Row>
				</Table.Header>
				<Table.Body>
					{#each data.consents as consent (consent.applicationId)}
						<Table.Row>
							<Table.Cell class="font-medium">{consent.applicationName}</Table.Cell>
							<Table.Cell>
								<span class="flex flex-wrap gap-1">
									{#each consent.scopes as scope (scope)}
										<Badge variant="outline">{scope}</Badge>
									{/each}
								</span>
							</Table.Cell>
							<Table.Cell class="text-muted-foreground">
								{consent.grantedAt ? formatDate(consent.grantedAt) : ''}
							</Table.Cell>
							<Table.Cell>
								<ConfirmForm
									action="?/revoke"
									label={m.apps_revoke()}
									title={m.apps_revoke_title({ application: consent.applicationName })}
									description={m.apps_revoke_description()}
									fields={{ application_id: consent.applicationId }}
								/>
							</Table.Cell>
						</Table.Row>
					{/each}
				</Table.Body>
			</Table.Root>
		{/if}
	</section>
</div>
