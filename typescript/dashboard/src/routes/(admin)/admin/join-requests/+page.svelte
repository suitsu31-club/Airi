<script lang="ts">
	import { resolve } from '$app/paths';
	import { IconUserQuestion } from '@tabler/icons-svelte';
	import { formatDate } from '#lib/admin.js';
	import ConfirmForm from '#lib/components/confirm-form.svelte';
	import Deferred from '#lib/components/deferred.svelte';
	import FormDialog from '#lib/components/form-dialog.svelte';
	import Pager from '#lib/components/pager.svelte';
	import WindowFields from '#lib/components/window-fields.svelte';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import { toastResults } from '#lib/toast.svelte.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	toastResults(
		() => form,
		(result) =>
			result.approved !== undefined
				? m.join_request_approved({ name: result.approved })
				: result.rejected !== undefined
					? m.join_request_rejected({ name: result.rejected })
					: null
	);
</script>

<div class="flex flex-col gap-6">
	<div class="flex flex-col gap-1">
		<h1 class="text-2xl font-semibold">
			{data.group === null ? m.admin_join_requests() : m.join_requests_of({ group: data.group.name })}
		</h1>
		{#if data.group !== null}
			<Button href={resolve('/(admin)/admin/join-requests')} variant="link" size="sm" class="self-start px-0">
				{m.join_requests_all()}
			</Button>
		{/if}
	</div>

	<Deferred value={data.listing}>
		{#snippet children({ groups, nextPage })}
			{#if groups.every((group) => group.requests.length === 0)}
				<Empty.Root class="border border-dashed">
					<Empty.Header>
						<Empty.Media variant="icon"><IconUserQuestion /></Empty.Media>
						<Empty.Title>{m.join_requests_none()}</Empty.Title>
					</Empty.Header>
				</Empty.Root>
			{:else}
				{#each groups as group (group.id)}
					<section class="flex flex-col gap-3">
						{#if data.group === null}
							<h2 class="text-xl font-semibold">
								<a
									href={resolve('/(admin)/admin/groups/[id]', { id: group.id })}
									class="underline-offset-4 hover:underline"
								>
									{group.name}
								</a>
							</h2>
						{/if}
						<Table.Root>
							<Table.Header>
								<Table.Row>
									<Table.Head>{m.members_name()}</Table.Head>
									<Table.Head>{m.join_request_requested_at()}</Table.Head>
									<Table.Head>{m.join_request_expires_at()}</Table.Head>
									<Table.Head><span class="sr-only">{m.actions()}</span></Table.Head>
								</Table.Row>
							</Table.Header>
							<Table.Body>
								{#each group.requests as request (request.memberId)}
									{@const fields = { group_id: group.id, member_id: request.memberId }}
									<Table.Row>
										<Table.Cell>
											<a
												href={resolve('/(admin)/admin/members/[id]', { id: request.memberId })}
												class="font-medium underline-offset-4 hover:underline"
											>
												{request.name}
											</a>
										</Table.Cell>
										<Table.Cell class="text-muted-foreground">
											{request.createdAt ? formatDate(request.createdAt) : ''}
										</Table.Cell>
										<Table.Cell class="text-muted-foreground">
											{request.expiresAt ? formatDate(request.expiresAt) : ''}
										</Table.Cell>
										<Table.Cell>
											<div class="flex justify-end gap-2">
												<FormDialog
													action="?/approve"
													label={m.join_request_approve()}
													title={m.join_request_approve_title({ name: request.name, group: group.name })}
													description={m.join_request_approve_description()}
													submit={m.join_request_approve()}
													variant="default"
													{fields}
												>
													<WindowFields id="approve-{group.id}-{request.memberId}" />
												</FormDialog>
												<ConfirmForm
													action="?/reject"
													label={m.join_request_reject()}
													title={m.join_request_reject_title({ name: request.name, group: group.name })}
													description={m.join_request_reject_description()}
													{fields}
												/>
											</div>
										</Table.Cell>
									</Table.Row>
								{/each}
							</Table.Body>
						</Table.Root>
						{#if group.more}
							<Button
								href={`${resolve('/(admin)/admin/join-requests')}?group=${group.id}`}
								variant="link"
								size="sm"
								class="self-start px-0"
							>
								{m.join_requests_more()}
							</Button>
						{/if}
					</section>
				{/each}
			{/if}
			<Pager next={nextPage} />
		{/snippet}
	</Deferred>
</div>
