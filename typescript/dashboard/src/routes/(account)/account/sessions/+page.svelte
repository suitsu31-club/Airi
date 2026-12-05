<script lang="ts">
	import { formatDate } from '#lib/admin.js';
	import ConfirmForm from '#lib/components/confirm-form.svelte';
	import FormAlert from '#lib/components/form-alert.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const done = $derived(form && 'done' in form ? form.done : null);
	const revoked = $derived(form && 'revoked' in form ? (form.revoked ?? null) : null);
</script>

<div class="flex flex-col gap-6">
	<div class="flex flex-wrap items-center gap-3">
		<h1 class="text-2xl font-semibold">{m.sessions_title()}</h1>
		{#if data.sessions.some((session) => !session.current)}
			<div class="ms-auto">
				<ConfirmForm
					action="?/revoke_others"
					label={m.sessions_revoke_others()}
					title={m.sessions_revoke_others_title()}
					description={m.sessions_revoke_others_description()}
					variant="outline"
				/>
			</div>
		{/if}
	</div>
	<FormAlert {form} />
	{#if done === 'revoked'}
		<Alert.Root><Alert.Description>{m.sessions_revoked()}</Alert.Description></Alert.Root>
	{:else if revoked !== null}
		<Alert.Root><Alert.Description>{m.sessions_revoked_others({ count: revoked })}</Alert.Description></Alert.Root>
	{/if}

	<Table.Root>
		<Table.Header>
			<Table.Row>
				<Table.Head>{m.sessions_device()}</Table.Head>
				<Table.Head>{m.sessions_ip()}</Table.Head>
				<Table.Head>{m.sessions_last_seen()}</Table.Head>
				<Table.Head>{m.created_at()}</Table.Head>
				<Table.Head><span class="sr-only">{m.actions()}</span></Table.Head>
			</Table.Row>
		</Table.Header>
		<Table.Body>
			{#each data.sessions as session (session.id)}
				<Table.Row>
					<Table.Cell>
						<span class="font-medium">{session.device}</span>
						{#if session.current}
							<Badge variant="secondary">{m.sessions_this_device()}</Badge>
						{/if}
					</Table.Cell>
					<Table.Cell class="text-muted-foreground">{session.ip ?? ''}</Table.Cell>
					<Table.Cell class="text-muted-foreground">
						{session.lastSeenAt ? formatDate(session.lastSeenAt) : ''}
					</Table.Cell>
					<Table.Cell class="text-muted-foreground">
						{session.createdAt ? formatDate(session.createdAt) : ''}
					</Table.Cell>
					<Table.Cell>
						{#if session.current}
							<ConfirmForm
								action="?/revoke"
								label={m.sessions_sign_out()}
								title={m.sessions_sign_out_title()}
								description={m.sessions_sign_out_description()}
								fields={{ session_id: session.id, current: 'true' }}
							/>
						{:else}
							<ConfirmForm
								action="?/revoke"
								label={m.sessions_revoke()}
								title={m.sessions_revoke_title()}
								description={m.sessions_revoke_description({ device: session.device })}
								fields={{ session_id: session.id, current: 'false' }}
							/>
						{/if}
					</Table.Cell>
				</Table.Row>
			{/each}
		</Table.Body>
	</Table.Root>
</div>
