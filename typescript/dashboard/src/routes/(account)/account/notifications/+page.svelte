<script lang="ts">
	import { enhance } from '$app/forms';
	import { IconBell } from '@tabler/icons-svelte';
	import { formatDate } from '#lib/admin.js';
	import Deferred from '#lib/components/deferred.svelte';
	import Pager from '#lib/components/pager.svelte';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as Item from '#lib/components/ui/item/index.js';
	import * as NativeSelect from '#lib/components/ui/native-select/index.js';
	import { Skeleton } from '#lib/components/ui/skeleton/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { formAction } from '#lib/form-action.js';
	import { m } from '#lib/paraglide/messages.js';
	import { toastResults } from '#lib/toast.svelte.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	toastResults(
		() => form,
		(result) => {
			if ('marked' in result) return m.notifications_marked({ count: result.marked ?? 0 });
			return result.done === 'saved' ? m.notifications_saved() : null;
		}
	);

	const CATEGORY_LABELS = {
		security: m.notifications_category_security,
		membership: m.notifications_category_membership,
		administration: m.notifications_category_administration
	};

	function channelLabel(channel: string): string {
		switch (channel) {
			case 'email':
				return m.notifications_channel_email();
			case 'inbox':
				return m.notifications_channel_inbox();
			default:
				return channel;
		}
	}
</script>

<div class="flex flex-col gap-8">
	<h1 class="text-2xl font-semibold">{m.notifications_title()}</h1>

	<section class="flex flex-col gap-4">
		<h2 class="text-xl font-semibold">{m.notifications_inbox()}</h2>
		<Deferred value={data.inbox}>
			{#snippet skeleton()}
				<div class="flex flex-col gap-2.5">
					{#each { length: 4 }, row (row)}
						<Skeleton class="h-20 w-full" />
					{/each}
				</div>
			{/snippet}
			{#snippet children({ items, nextPage })}
				{#if items.length === 0}
					<Empty.Root class="border border-dashed">
						<Empty.Header>
							<Empty.Media variant="icon"><IconBell /></Empty.Media>
							<Empty.Title>{m.notifications_inbox_none()}</Empty.Title>
						</Empty.Header>
					</Empty.Root>
				{:else}
					{#if items.some((item) => item.unread)}
						<form method="POST" action={formAction('read_all')} use:enhance class="self-end">
							<Button type="submit" variant="outline" size="sm">{m.notifications_mark_all_read()}</Button>
						</form>
					{/if}
					<Item.Group>
						{#each items as item (item.id)}
							<Item.Root variant={item.unread ? 'outline' : 'muted'} size="sm">
								<Item.Media variant="icon"><IconBell /></Item.Media>
								<Item.Content>
									<Item.Title>
										{item.title}
										{#if item.unread}
											<Badge>{m.notifications_unread()}</Badge>
										{/if}
									</Item.Title>
									<Item.Description class="line-clamp-none whitespace-pre-line">{item.body}</Item.Description>
									{#if item.createdAt}
										<Item.Description>{formatDate(item.createdAt)}</Item.Description>
									{/if}
								</Item.Content>
								{#if item.unread}
									<Item.Actions>
										<form method="POST" action={formAction('read')} use:enhance>
											<input type="hidden" name="item_id" value={item.id} />
											<Button type="submit" variant="ghost" size="sm">{m.notifications_mark_read()}</Button>
										</form>
									</Item.Actions>
								{/if}
							</Item.Root>
						{/each}
					</Item.Group>
				{/if}
				<Pager next={nextPage} />
			{/snippet}
		</Deferred>
	</section>

	<section class="flex flex-col gap-4">
		<div class="flex flex-col gap-1">
			<h2 class="text-xl font-semibold">{m.notifications_preferences()}</h2>
			<p class="text-sm text-muted-foreground">{m.notifications_preferences_hint()}</p>
		</div>
		<Table.Root>
			<Table.Header>
				<Table.Row>
					<Table.Head>{m.notifications_category()}</Table.Head>
					<Table.Head>{m.notifications_channel()}</Table.Head>
					<Table.Head>{m.notifications_setting()}</Table.Head>
				</Table.Row>
			</Table.Header>
			<Table.Body>
				{#each data.preferences as preference (`${preference.category}/${preference.channel}`)}
					{@const id = `preference-${preference.category}-${preference.channel}`}
					<Table.Row>
						<Table.Cell class="font-medium">{CATEGORY_LABELS[preference.category]()}</Table.Cell>
						<Table.Cell>{channelLabel(preference.channel)}</Table.Cell>
						<Table.Cell>
							<form
								method="POST"
								action={formAction('preference')}
								use:enhance={() =>
									({ update }) =>
										update({ reset: false })}
								class="flex items-center gap-2"
							>
								<label for={id} class="sr-only">
									{m.notifications_setting_label({
										category: CATEGORY_LABELS[preference.category](),
										channel: channelLabel(preference.channel)
									})}
								</label>
								<NativeSelect.Root {id} name="setting" value={preference.setting}>
									<NativeSelect.Option value="default">{m.notifications_default()}</NativeSelect.Option>
									<NativeSelect.Option value="on">{m.notifications_on()}</NativeSelect.Option>
									<NativeSelect.Option value="off">{m.notifications_off()}</NativeSelect.Option>
								</NativeSelect.Root>
								<Button type="submit" variant="outline" size="sm">{m.notifications_save()}</Button>
							</form>
						</Table.Cell>
					</Table.Row>
				{/each}
			</Table.Body>
		</Table.Root>
	</section>
</div>
