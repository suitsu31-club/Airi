<script lang="ts">
	import * as Field from '#lib/components/ui/field/index.js';
	import * as NativeSelect from '#lib/components/ui/native-select/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/** The `role_id` field: one of `roles`. */
	let { id, roles }: { id: string; roles: { id: string; name: string }[] } = $props();
</script>

<Field.Field>
	<Field.FieldLabel for={id}>{m.grant_role()}</Field.FieldLabel>
	<NativeSelect.Root {id} name="role_id" required class="w-full">
		{#each roles as role (role.id)}
			<NativeSelect.Option value={role.id}>{role.name}</NativeSelect.Option>
		{/each}
	</NativeSelect.Root>
</Field.Field>
