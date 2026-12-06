<script lang="ts">
	import type { ApplicationFormValues } from '#lib/applications.js';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { Checkbox } from '#lib/components/ui/checkbox/index.js';
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import * as NativeSelect from '#lib/components/ui/native-select/index.js';
	import { Textarea } from '#lib/components/ui/textarea/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/**
	 * The fields of an application's form (`applicationForm` reads them).
	 * Without `application` it is a new one's, whose client type is picked
	 * here; an existing one's type never changes.
	 */
	let { application, disabled = false }: { application?: ApplicationFormValues | undefined; disabled?: boolean } =
		$props();

	/** The scopes besides `openid`, which is always allowed. */
	const SCOPES = ['profile', 'email', 'groups', 'roles', 'offline_access'] as const;

	/** A lifetime field's value: empty for the default. */
	const lifetime = (secs: number | undefined) => (secs ? String(secs) : '');
</script>

<Field.Field>
	<Field.FieldLabel for="application-name">{m.application_name()}</Field.FieldLabel>
	<Input id="application-name" name="name" value={application?.name ?? ''} required {disabled} />
</Field.Field>
<Field.Field>
	<Field.FieldLabel for="application-launch-url">{m.application_launch_url()}</Field.FieldLabel>
	<Input id="application-launch-url" name="launch_url" type="url" value={application?.launchUrl ?? ''} {disabled} />
	<Field.FieldDescription>{m.application_launch_url_hint()}</Field.FieldDescription>
</Field.Field>
<Field.Field>
	<Field.FieldLabel for="application-icon-url">{m.application_icon_url()}</Field.FieldLabel>
	<Input id="application-icon-url" name="icon_url" type="url" value={application?.iconUrl ?? ''} {disabled} />
</Field.Field>
<Field.Field>
	<Field.FieldLabel for="application-client-type">{m.application_client_type()}</Field.FieldLabel>
	{#if application === undefined}
		<NativeSelect.Root id="application-client-type" name="client_type" value="confidential">
			<NativeSelect.Option value="confidential">{m.application_client_confidential()}</NativeSelect.Option>
			<NativeSelect.Option value="public">{m.application_client_public()}</NativeSelect.Option>
		</NativeSelect.Root>
		<Field.FieldDescription>{m.application_client_type_hint()}</Field.FieldDescription>
	{:else}
		<p id="application-client-type">
			<Badge variant="secondary">
				{application.clientType === 'public' ? m.application_client_public() : m.application_client_confidential()}
			</Badge>
		</p>
	{/if}
</Field.Field>
<Field.Field>
	<Field.FieldLabel for="application-redirect-uris">{m.application_redirect_uris()}</Field.FieldLabel>
	<Textarea
		id="application-redirect-uris"
		name="redirect_uris"
		value={application?.redirectUris.join('\n') ?? ''}
		required
		{disabled}
	/>
	<Field.FieldDescription>{m.application_redirect_uris_hint()}</Field.FieldDescription>
</Field.Field>
<Field.Field>
	<Field.FieldLabel for="application-post-logout-redirect-uris">
		{m.application_post_logout_redirect_uris()}
	</Field.FieldLabel>
	<Textarea
		id="application-post-logout-redirect-uris"
		name="post_logout_redirect_uris"
		value={application?.postLogoutRedirectUris.join('\n') ?? ''}
		{disabled}
	/>
	<Field.FieldDescription>{m.application_uris_one_per_line()}</Field.FieldDescription>
</Field.Field>
<Field.Field>
	<Field.FieldLabel for="application-backchannel-logout-uri">{m.application_backchannel_logout_uri()}</Field.FieldLabel>
	<Input
		id="application-backchannel-logout-uri"
		name="backchannel_logout_uri"
		type="url"
		value={application?.backchannelLogoutUri ?? ''}
		{disabled}
	/>
	<Field.FieldDescription>{m.application_backchannel_logout_uri_hint()}</Field.FieldDescription>
</Field.Field>
<Field.FieldSet>
	<Field.FieldLegend variant="label">{m.application_scopes()}</Field.FieldLegend>
	<Field.FieldDescription>{m.application_scopes_hint()}</Field.FieldDescription>
	<Field.FieldGroup class="gap-3">
		{#each SCOPES as scope (scope)}
			<Field.Field orientation="horizontal">
				<Checkbox
					id="application-scope-{scope}"
					name="scopes"
					value={scope}
					checked={application === undefined
						? scope === 'profile' || scope === 'email'
						: application.allowedScopes.includes(scope)}
					{disabled}
				/>
				<Field.FieldLabel for="application-scope-{scope}"><code class="text-xs">{scope}</code></Field.FieldLabel>
			</Field.Field>
		{/each}
	</Field.FieldGroup>
</Field.FieldSet>
<Field.FieldSet>
	<Field.FieldLegend variant="label">{m.application_claims()}</Field.FieldLegend>
	<Field.Field>
		<Field.FieldLabel for="application-groups-claim">{m.application_groups_claim()}</Field.FieldLabel>
		<Input
			id="application-groups-claim"
			name="groups_claim"
			placeholder="groups"
			value={application?.groupsClaim ?? ''}
			{disabled}
		/>
	</Field.Field>
	<Field.Field>
		<Field.FieldLabel for="application-roles-claim">{m.application_roles_claim()}</Field.FieldLabel>
		<Input
			id="application-roles-claim"
			name="roles_claim"
			placeholder="roles"
			value={application?.rolesClaim ?? ''}
			{disabled}
		/>
	</Field.Field>
	<Field.Field>
		<Field.FieldLabel for="application-group-filter">{m.application_group_filter()}</Field.FieldLabel>
		<Textarea
			id="application-group-filter"
			name="group_filter"
			value={application?.groupFilter.join('\n') ?? ''}
			{disabled}
		/>
		<Field.FieldDescription>{m.application_group_filter_hint()}</Field.FieldDescription>
	</Field.Field>
	<Field.Field orientation="horizontal">
		<Checkbox
			id="application-profile-in-id-token"
			name="profile_in_id_token"
			value="true"
			checked={application?.profileInIdToken ?? false}
			{disabled}
		/>
		<Field.FieldLabel for="application-profile-in-id-token">{m.application_profile_in_id_token()}</Field.FieldLabel>
	</Field.Field>
</Field.FieldSet>
<Field.Field>
	<Field.FieldLabel for="application-consent-policy">{m.application_consent_policy()}</Field.FieldLabel>
	<NativeSelect.Root
		id="application-consent-policy"
		name="consent_policy"
		value={application?.consentPolicy ?? 'explicit'}
		{disabled}
	>
		<NativeSelect.Option value="explicit">{m.application_consent_explicit()}</NativeSelect.Option>
		<NativeSelect.Option value="first_party">{m.application_consent_first_party()}</NativeSelect.Option>
	</NativeSelect.Root>
</Field.Field>
<Field.FieldSet>
	<Field.FieldLegend variant="label">{m.application_lifetimes()}</Field.FieldLegend>
	<Field.FieldDescription>{m.application_lifetimes_hint()}</Field.FieldDescription>
	<div class="grid gap-4 sm:grid-cols-3">
		<Field.Field>
			<Field.FieldLabel for="application-access-token">{m.application_access_token_lifetime()}</Field.FieldLabel>
			<Input
				id="application-access-token"
				name="access_token_lifetime_secs"
				type="number"
				min="60"
				step="1"
				value={lifetime(application?.accessTokenLifetimeSecs)}
				{disabled}
			/>
		</Field.Field>
		<Field.Field>
			<Field.FieldLabel for="application-id-token">{m.application_id_token_lifetime()}</Field.FieldLabel>
			<Input
				id="application-id-token"
				name="id_token_lifetime_secs"
				type="number"
				min="60"
				step="1"
				value={lifetime(application?.idTokenLifetimeSecs)}
				{disabled}
			/>
		</Field.Field>
		<Field.Field>
			<Field.FieldLabel for="application-refresh-token">{m.application_refresh_token_lifetime()}</Field.FieldLabel>
			<Input
				id="application-refresh-token"
				name="refresh_token_lifetime_secs"
				type="number"
				min="60"
				step="1"
				value={lifetime(application?.refreshTokenLifetimeSecs)}
				{disabled}
			/>
		</Field.Field>
	</div>
</Field.FieldSet>
