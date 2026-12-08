<script lang="ts">
	import FormSelect from '#lib/components/form-select.svelte';
	import * as Field from '#lib/components/ui/field/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/** The `role_id` field: one of `roles`. */
	let { id, roles }: { id: string; roles: { id: string; name: string }[] } = $props();
</script>

<Field.Field>
	<Field.FieldLabel for={id}>{m.grant_role()}</Field.FieldLabel>
	<FormSelect
		{id}
		name="role_id"
		required
		class="w-full"
		value={roles[0]?.id}
		items={roles.map((role) => ({ value: role.id, label: role.name }))}
	/>
</Field.Field>
