<script lang="ts">
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import { Textarea } from '#lib/components/ui/textarea/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/** The `name` and `description` fields of a role's form. */
	let { id, role }: { id: string; role?: { name: string; description: string } | undefined } = $props();
</script>

<Field.Field>
	<Field.FieldLabel for="{id}-name">{m.role_name()}</Field.FieldLabel>
	<Input id="{id}-name" name="name" value={role?.name ?? ''} required />
</Field.Field>
<Field.Field>
	<Field.FieldLabel for="{id}-description">{m.role_description()}</Field.FieldLabel>
	<Textarea id="{id}-description" name="description" value={role?.description ?? ''} />
</Field.Field>
