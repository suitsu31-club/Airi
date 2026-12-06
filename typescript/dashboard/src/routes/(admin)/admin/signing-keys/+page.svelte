<script lang="ts">
	import { IconKey } from '@tabler/icons-svelte';
	import { can } from '#lib/abilities.js';
	import { formatDate } from '#lib/admin.js';
	import ConfirmForm from '#lib/components/confirm-form.svelte';
	import CopyButton from '#lib/components/copy-button.svelte';
	import Deferred from '#lib/components/deferred.svelte';
	import { Badge, type BadgeVariant } from '#lib/components/ui/badge/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import { toastResults } from '#lib/toast.svelte.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const mayWrite = $derived(can(data.abilities, 'connection.signing_keys.write'));

	const LABELS = {
		pending: m.signing_keys_state_pending,
		active: m.signing_keys_state_active,
		retiring: m.signing_keys_state_retiring,
		retired: m.signing_keys_state_retired
	};
	const VARIANTS: Record<keyof typeof LABELS, BadgeVariant> = {
		pending: 'secondary',
		active: 'default',
		retiring: 'outline',
		retired: 'outline'
	};

	toastResults(
		() => form,
		(result) => {
			switch (result.done) {
				case 'rotated':
					return m.signing_keys_rotated();
				case 'saml_started':
					return m.saml_certificates_started();
				case 'saml_activated':
					return m.saml_certificates_activated();
				case 'saml_cancelled':
					return m.saml_certificates_cancelled();
				default:
					return null;
			}
		}
	);
</script>

<div class="flex flex-col gap-6">
	<div class="flex flex-wrap items-center gap-3">
		<div class="flex flex-col gap-1">
			<h1 class="text-2xl font-semibold">{m.admin_signing_keys()}</h1>
			<p class="text-sm text-muted-foreground">{m.signing_keys_hint()}</p>
		</div>
		{#if mayWrite}
			<div class="ms-auto">
				<ConfirmForm
					action="?/rotate"
					label={m.signing_keys_rotate()}
					title={m.signing_keys_rotate_title()}
					description={m.signing_keys_rotate_description()}
					variant="default"
				/>
			</div>
		{/if}
	</div>

	<Deferred value={data.keys}>
		{#snippet children(keys)}
			{#if keys.length === 0}
				<Empty.Root class="border border-dashed">
					<Empty.Header>
						<Empty.Media variant="icon"><IconKey /></Empty.Media>
						<Empty.Title>{m.signing_keys_none()}</Empty.Title>
					</Empty.Header>
				</Empty.Root>
			{:else}
				<Table.Root>
					<Table.Header>
						<Table.Row>
							<Table.Head>{m.signing_keys_kid()}</Table.Head>
							<Table.Head>{m.signing_keys_state()}</Table.Head>
							<Table.Head>{m.created_at()}</Table.Head>
							<Table.Head>{m.signing_keys_activated()}</Table.Head>
							<Table.Head>{m.signing_keys_retired()}</Table.Head>
						</Table.Row>
					</Table.Header>
					<Table.Body>
						{#each keys as key (key.id)}
							<Table.Row>
								<Table.Cell><code class="text-xs">{key.id}</code></Table.Cell>
								<Table.Cell>
									{#if key.state !== null}
										<Badge variant={VARIANTS[key.state]}>{LABELS[key.state]()}</Badge>
									{/if}
								</Table.Cell>
								<Table.Cell class="text-muted-foreground">
									{key.createdAt ? formatDate(key.createdAt) : ''}
								</Table.Cell>
								<Table.Cell class="text-muted-foreground">
									{#if key.activatedAt}
										{formatDate(key.activatedAt)}
									{:else if key.activatesAt}
										{m.signing_keys_scheduled({ date: formatDate(key.activatesAt) })}
									{/if}
								</Table.Cell>
								<Table.Cell class="text-muted-foreground">
									{#if key.retiredAt}
										{formatDate(key.retiredAt)}
									{:else if key.retireAt}
										{m.signing_keys_scheduled({ date: formatDate(key.retireAt) })}
									{/if}
								</Table.Cell>
							</Table.Row>
						{/each}
					</Table.Body>
				</Table.Root>
			{/if}
		{/snippet}
	</Deferred>

	<section class="flex flex-col gap-4">
		<div class="flex flex-wrap items-center gap-3">
			<div class="flex flex-col gap-1">
				<h2 class="text-xl font-semibold">{m.saml_certificates_title()}</h2>
				<p class="text-sm text-muted-foreground">{m.saml_certificates_hint()}</p>
			</div>
		</div>
		<Deferred value={data.samlCertificates}>
			{#snippet children(certificates)}
				{#if mayWrite && !certificates.some((certificate) => certificate.state === 'pending')}
					<div>
						<ConfirmForm
							action="?/saml_start"
							label={m.saml_certificates_start()}
							title={m.saml_certificates_start_title()}
							description={m.saml_certificates_start_description()}
							variant="default"
						/>
					</div>
				{/if}
				<Table.Root>
					<Table.Header>
						<Table.Row>
							<Table.Head>{m.saml_certificates_fingerprint()}</Table.Head>
							<Table.Head>{m.signing_keys_state()}</Table.Head>
							<Table.Head>{m.created_at()}</Table.Head>
							<Table.Head>{m.signing_keys_activated()}</Table.Head>
							<Table.Head>{m.saml_certificates_expires()}</Table.Head>
							<Table.Head></Table.Head>
						</Table.Row>
					</Table.Header>
					<Table.Body>
						{#each certificates as certificate (certificate.id)}
							<Table.Row>
								<Table.Cell class="max-w-64 whitespace-normal">
									<code class="text-xs break-all">{certificate.fingerprint}</code>
								</Table.Cell>
								<Table.Cell>
									{#if certificate.state !== null}
										<Badge variant={VARIANTS[certificate.state]}>{LABELS[certificate.state]()}</Badge>
									{/if}
								</Table.Cell>
								<Table.Cell class="text-muted-foreground">
									{certificate.createdAt ? formatDate(certificate.createdAt) : ''}
								</Table.Cell>
								<Table.Cell class="text-muted-foreground">
									{certificate.activatedAt ? formatDate(certificate.activatedAt) : ''}
								</Table.Cell>
								<Table.Cell class="text-muted-foreground">
									{certificate.notAfter ? formatDate(certificate.notAfter) : ''}
								</Table.Cell>
								<Table.Cell>
									<div class="flex flex-wrap justify-end gap-2">
										{#if certificate.state !== 'retired'}
											<CopyButton value={certificate.pem} />
										{/if}
										{#if certificate.state === 'pending' && mayWrite}
											<ConfirmForm
												action="?/saml_activate"
												fields={{ id: certificate.id }}
												label={m.saml_certificates_activate()}
												title={m.saml_certificates_activate_title()}
												description={m.saml_certificates_activate_description()}
												variant="default"
											/>
											<ConfirmForm
												action="?/saml_cancel"
												fields={{ id: certificate.id }}
												label={m.saml_certificates_cancel()}
												title={m.saml_certificates_cancel_title()}
												description={m.saml_certificates_cancel_description()}
											/>
										{/if}
									</div>
								</Table.Cell>
							</Table.Row>
						{/each}
					</Table.Body>
				</Table.Root>
			{/snippet}
		</Deferred>
	</section>
</div>
