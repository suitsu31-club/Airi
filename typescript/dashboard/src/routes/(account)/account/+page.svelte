<script lang="ts">
	import { enhance } from '$app/forms';
	import { formatDate } from '#lib/admin.js';
	import ConfirmForm from '#lib/components/confirm-form.svelte';
	import FormAlert from '#lib/components/form-alert.svelte';
	import FormDialog from '#lib/components/form-dialog.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import * as Card from '#lib/components/ui/card/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import * as NativeSelect from '#lib/components/ui/native-select/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const done = $derived(form && 'done' in form ? form.done : null);
	const requested = $derived(
		form && 'requested' in form ? data.addresses.find(({ id }) => id === form.requested) : undefined
	);
	const requestedUntil = $derived(form && 'expiresAt' in form ? form.expiresAt : null);
	/** The languages the member may pick; a locale set elsewhere stays listed. */
	const locales = $derived([
		{ value: 'en', label: m.account_locale_en() },
		{ value: 'ja', label: m.account_locale_ja() },
		...(data.profile.locale === '' || ['en', 'ja'].includes(data.profile.locale)
			? []
			: [{ value: data.profile.locale, label: data.profile.locale }])
	]);
</script>

<div class="flex flex-col gap-8">
	<h1 class="text-2xl font-semibold">{m.account_title()}</h1>

	<FormAlert {form} />
	{#if done === 'profile'}
		<Alert.Root><Alert.Description>{m.account_profile_saved()}</Alert.Description></Alert.Root>
	{:else if done === 'username'}
		<Alert.Root><Alert.Description>{m.account_username_saved()}</Alert.Description></Alert.Root>
	{:else if done === 'address_added'}
		<Alert.Root><Alert.Description>{m.account_address_added()}</Alert.Description></Alert.Root>
	{:else if done === 'address_removed'}
		<Alert.Root><Alert.Description>{m.account_address_removed()}</Alert.Description></Alert.Root>
	{:else if done === 'primary'}
		<Alert.Root><Alert.Description>{m.account_address_primary_set()}</Alert.Description></Alert.Root>
	{:else if done === 'notification'}
		<Alert.Root><Alert.Description>{m.account_address_notification_set()}</Alert.Description></Alert.Root>
	{:else if done === 'verified'}
		<Alert.Root><Alert.Description>{m.account_address_verified_done()}</Alert.Description></Alert.Root>
	{/if}
	{#if requested}
		<Alert.Root>
			<Alert.Description>
				{requestedUntil
					? m.account_address_code_sent({ address: requested.address, date: formatDate(requestedUntil) })
					: m.account_address_code_sent_now({ address: requested.address })}
			</Alert.Description>
		</Alert.Root>
	{/if}

	<div class="grid gap-6 lg:grid-cols-2">
		<Card.Root>
			<Card.Header>
				<Card.Title><h2>{m.account_profile()}</h2></Card.Title>
				<Card.Description>{m.account_profile_description()}</Card.Description>
			</Card.Header>
			<Card.Content>
				<form method="POST" action="?/profile" use:enhance={() => ({ update }) => update({ reset: false })}>
					<Field.FieldGroup>
						<Field.Field>
							<Field.FieldLabel for="display_name">{m.member_display_name()}</Field.FieldLabel>
							<Input
								id="display_name"
								name="display_name"
								autocomplete="name"
								value={data.profile.displayName}
								required
							/>
						</Field.Field>
						<Field.Field>
							<Field.FieldLabel for="locale">{m.account_locale()}</Field.FieldLabel>
							<NativeSelect.Root id="locale" name="locale" value={data.profile.locale} class="w-full">
								<NativeSelect.Option value="">{m.account_locale_default()}</NativeSelect.Option>
								{#each locales as locale (locale.value)}
									<NativeSelect.Option value={locale.value}>{locale.label}</NativeSelect.Option>
								{/each}
							</NativeSelect.Root>
							<Field.FieldDescription>{m.account_locale_hint()}</Field.FieldDescription>
						</Field.Field>
						<Button type="submit" class="self-start">{m.save()}</Button>
					</Field.FieldGroup>
				</form>
			</Card.Content>
		</Card.Root>

		<Card.Root>
			<Card.Header>
				<Card.Title><h2>{m.members_username()}</h2></Card.Title>
				<Card.Description>{m.account_username_description()}</Card.Description>
			</Card.Header>
			<Card.Content>
				<form method="POST" action="?/username" use:enhance={() => ({ update }) => update({ reset: false })}>
					<Field.FieldGroup>
						<Field.Field>
							<Field.FieldLabel for="username">{m.members_username()}</Field.FieldLabel>
							<Input
								id="username"
								name="username"
								autocomplete="username"
								autocapitalize="none"
								spellcheck="false"
								value={data.profile.username}
								required
							/>
						</Field.Field>
						<Button type="submit" variant="outline" class="self-start">{m.account_username_change()}</Button>
					</Field.FieldGroup>
				</form>
			</Card.Content>
		</Card.Root>
	</div>

	<section class="flex flex-col gap-4">
		<div class="flex items-center gap-3">
			<div class="flex flex-col gap-1">
				<h2 class="text-xl font-semibold">{m.account_addresses()}</h2>
				<p class="text-sm text-muted-foreground">{m.account_addresses_description()}</p>
			</div>
			<div class="ms-auto">
				<FormDialog
					action="?/add_address"
					label={m.account_address_add()}
					title={m.account_address_add_title()}
					description={m.account_address_add_description()}
					submit={m.account_address_add()}
					variant="default"
				>
					<Field.Field>
						<Field.FieldLabel for="add-address">{m.account_address()}</Field.FieldLabel>
						<Input id="add-address" name="address" type="email" autocomplete="email" required />
					</Field.Field>
				</FormDialog>
			</div>
		</div>

		{#if data.addresses.length === 0}
			<p class="text-muted-foreground">{m.account_addresses_none()}</p>
		{:else}
			<Table.Root>
				<Table.Header>
					<Table.Row>
						<Table.Head>{m.account_address()}</Table.Head>
						<Table.Head><span class="sr-only">{m.actions()}</span></Table.Head>
					</Table.Row>
				</Table.Header>
				<Table.Body>
					{#each data.addresses as address (address.id)}
						{@const fields = { address_id: address.id }}
						<Table.Row>
							<Table.Cell>
								<span class="flex flex-wrap items-center gap-2">
									{address.address}
									{#if address.verified}
										<Badge variant="secondary">{m.account_address_verified()}</Badge>
									{:else}
										<Badge variant="outline">{m.member_address_unverified()}</Badge>
									{/if}
									{#if address.isPrimary}<Badge>{m.member_address_primary()}</Badge>{/if}
									{#if address.isNotification}<Badge variant="secondary">{m.account_address_notices()}</Badge>{/if}
								</span>
							</Table.Cell>
							<Table.Cell>
								<div class="flex flex-wrap justify-end gap-2">
									{#if !address.verified}
										<form method="POST" action="?/request_verification" use:enhance>
											<input type="hidden" name="address_id" value={address.id} />
											<Button type="submit" variant="outline" size="sm">{m.account_address_send_code()}</Button>
										</form>
										<FormDialog
											action="?/verify_code"
											label={m.account_address_enter_code()}
											title={m.account_address_code_title({ address: address.address })}
											description={m.account_address_code_description()}
											submit={m.account_address_verify()}
											{fields}
										>
											<Field.Field>
												<Field.FieldLabel for="code-{address.id}">{m.account_address_code()}</Field.FieldLabel>
												<Input
													id="code-{address.id}"
													name="code"
													autocomplete="one-time-code"
													inputmode="numeric"
													required
												/>
											</Field.Field>
										</FormDialog>
									{:else}
										{#if !address.isPrimary}
											<ConfirmForm
												action="?/set_primary"
												label={m.account_address_make_primary()}
												title={m.account_address_make_primary_title({ address: address.address })}
												description={m.account_address_make_primary_description()}
												variant="outline"
												{fields}
											/>
										{/if}
										{#if address.isNotification}
											<ConfirmForm
												action="?/set_notification"
												label={m.account_address_notify_all()}
												title={m.account_address_notify_all_title()}
												description={m.account_address_notify_all_description()}
												variant="outline"
												fields={{ address_id: '' }}
											/>
										{:else}
											<ConfirmForm
												action="?/set_notification"
												label={m.account_address_notify()}
												title={m.account_address_notify_title({ address: address.address })}
												description={m.account_address_notify_description()}
												variant="outline"
												{fields}
											/>
										{/if}
									{/if}
									<ConfirmForm
										action="?/remove_address"
										label={m.account_address_remove()}
										title={m.account_address_remove_title({ address: address.address })}
										description={m.account_address_remove_description()}
										{fields}
									/>
								</div>
							</Table.Cell>
						</Table.Row>
					{/each}
				</Table.Body>
			</Table.Root>
		{/if}
	</section>
</div>
