<script lang="ts">
	import { enhance } from '$app/forms';
	import { can } from '#lib/abilities.js';
	import FormAlert from '#lib/components/form-alert.svelte';
	import * as Alert from '#lib/components/ui/alert/index.js';
	import { Button } from '#lib/components/ui/button/index.js';
	import { Checkbox } from '#lib/components/ui/checkbox/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import * as NativeSelect from '#lib/components/ui/native-select/index.js';
	import { Textarea } from '#lib/components/ui/textarea/index.js';
	import { formAction } from '#lib/form-action.js';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const settings = $derived(data.settings);
	const mayWrite = $derived(can(data.abilities, 'membership.site.write'));
	const saved = $derived(form && 'done' in form && form.done === 'saved');
</script>

<div class="flex flex-col gap-6">
	<div class="flex flex-col gap-1">
		<h1 class="text-2xl font-semibold">{m.admin_site()}</h1>
		<p class="text-muted-foreground">{m.site_description()}</p>
	</div>

	<FormAlert {form} />
	{#if saved}
		<Alert.Root><Alert.Description>{m.site_saved()}</Alert.Description></Alert.Root>
	{/if}

	<form method="POST" action={formAction('update')} use:enhance={() => ({ update }) => update({ reset: false })}>
		<Field.FieldGroup>
			<Field.Field>
				<Field.FieldLabel for="site-name">{m.site_name()}</Field.FieldLabel>
				<Input id="site-name" name="site_name" value={settings.siteName} required disabled={!mayWrite} />
			</Field.Field>
			<Field.Field>
				<Field.FieldLabel for="site-description">{m.site_site_description()}</Field.FieldLabel>
				<Textarea
					id="site-description"
					name="site_description"
					value={settings.siteDescription}
					disabled={!mayWrite}
				/>
			</Field.Field>
			<Field.Field>
				<Field.FieldLabel for="register-mode">{m.site_register_mode()}</Field.FieldLabel>
				<NativeSelect.Root
					id="register-mode"
					name="register_mode"
					value={settings.registerMode ?? 'only_invited'}
					disabled={!mayWrite}
				>
					<NativeSelect.Option value="public_available">{m.site_register_public_available()}</NativeSelect.Option>
					<NativeSelect.Option value="only_invited">{m.site_register_only_invited()}</NativeSelect.Option>
					<NativeSelect.Option value="close">{m.site_register_close()}</NativeSelect.Option>
				</NativeSelect.Root>
			</Field.Field>
			<Field.Field>
				<Field.FieldLabel for="default-locale">{m.site_default_locale()}</Field.FieldLabel>
				<Input
					id="default-locale"
					name="default_locale"
					value={settings.defaultLocale}
					required
					autocapitalize="none"
					spellcheck="false"
					disabled={!mayWrite}
				/>
				<Field.FieldDescription>{m.site_default_locale_hint()}</Field.FieldDescription>
			</Field.Field>
			<Field.Field>
				<Field.FieldLabel for="web-origin">{m.site_web_origin()}</Field.FieldLabel>
				<Input
					id="web-origin"
					name="web_origin"
					type="url"
					value={settings.webOrigin}
					required
					disabled={!mayWrite}
				/>
				<Field.FieldDescription>{m.site_web_origin_hint()}</Field.FieldDescription>
			</Field.Field>
			{#if mayWrite}
				<Field.Field orientation="horizontal">
					<Checkbox id="confirm-origin" name="confirm_origin" value="on" />
					<Field.FieldContent>
						<Field.FieldLabel for="confirm-origin">{m.site_confirm_origin()}</Field.FieldLabel>
						<Field.FieldDescription>{m.site_confirm_origin_hint()}</Field.FieldDescription>
					</Field.FieldContent>
				</Field.Field>
				<Button type="submit" class="self-start">{m.save()}</Button>
			{/if}
		</Field.FieldGroup>
	</form>
</div>
