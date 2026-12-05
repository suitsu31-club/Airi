<script lang="ts">
	import { enhance } from '$app/forms';
	import { IconBell } from '@tabler/icons-svelte';
	import { formatDate } from '#lib/admin.js';
	import FormAlert from '#lib/components/form-alert.svelte';
	import Pager from '#lib/components/pager.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Empty from '#lib/components/ui/empty/index.js';
	import * as NativeSelect from '#lib/components/ui/native-select/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { formAction } from '#lib/form-action.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const done = $derived(form && 'done' in form ? form.done : null);
	const marked = $derived(form && 'marked' in form ? (form.marked ?? null) : null);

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
	<FormAlert {form} />
	{#if done === 'saved'}
		<Alert.Root><Alert.Description>{m.notifications_saved()}</Alert.Description></Alert.Root>
	{:else if marked !== null}
		<Alert.Root><Alert.Description>{m.notifications_marked({ count: marked })}</Alert.Description></Alert.Root>
	{/if}

	<section class="flex flex-col gap-4">
		<div class="flex flex-wrap items-center gap-3">
			<h2 class="text-xl font-semibold">{m.notifications_inbox()}</h2>
			{#if data.items.some((item) => item.unread)}
				<form method="POST" action={formAction('read_all')} use:enhance class="ms-auto">
					<Button type="submit" variant="outline" size="sm">{m.notifications_mark_all_read()}</Button>
				</form>
			{/if}
		</div>
		{#if data.items.length === 0}
			<Empty.Root>
				<Empty.Header>
					<Empty.Media variant="icon"><IconBell /></Empty.Media>
					<Empty.Title>{m.notifications_inbox_none()}</Empty.Title>
				</Empty.Header>
			</Empty.Root>
		{:else}
			<Table.Root>
				<Table.Header>
					<Table.Row>
						<Table.Head>{m.notifications_notice()}</Table.Head>
						<Table.Head>{m.notifications_received()}</Table.Head>
						<Table.Head><span class="sr-only">{m.actions()}</span></Table.Head>
					</Table.Row>
				</Table.Header>
				<Table.Body>
					{#each data.items as item (item.id)}
						<Table.Row>
							<Table.Cell class="max-w-xl whitespace-normal">
								<div class="flex flex-col gap-1">
									<span class="flex items-center gap-2">
										<span class={item.unread ? 'font-semibold' : 'font-medium'}>{item.title}</span>
										{#if item.unread}
											<Badge>{m.notifications_unread()}</Badge>
										{/if}
									</span>
									<span class="text-sm whitespace-pre-line text-muted-foreground">{item.body}</span>
								</div>
							</Table.Cell>
							<Table.Cell class="whitespace-nowrap text-muted-foreground">
								{item.createdAt ? formatDate(item.createdAt) : ''}
							</Table.Cell>
							<Table.Cell>
								{#if item.unread}
									<form method="POST" action={formAction('read')} use:enhance>
										<input type="hidden" name="item_id" value={item.id} />
										<Button type="submit" variant="ghost" size="sm">{m.notifications_mark_read()}</Button>
									</form>
								{/if}
							</Table.Cell>
						</Table.Row>
					{/each}
				</Table.Body>
			</Table.Root>
		{/if}
		<Pager next={data.nextPage} />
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
