<script lang="ts">
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import { Textarea } from '#lib/components/ui/textarea/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/** The `name`, `slug` and `description` fields of a group's form. */
	let {
		id,
		group
	}: { id: string; group?: { name: string; slug: string; description: string } | undefined } = $props();
</script>

<Field.Field>
	<Field.FieldLabel for="{id}-name">{m.group_name()}</Field.FieldLabel>
	<Input id="{id}-name" name="name" value={group?.name ?? ''} required />
</Field.Field>
<Field.Field>
	<Field.FieldLabel for="{id}-slug">{m.group_slug()}</Field.FieldLabel>
	<Input id="{id}-slug" name="slug" value={group?.slug ?? ''} autocapitalize="none" spellcheck="false" required />
	<Field.FieldDescription>{m.group_slug_hint()}</Field.FieldDescription>
</Field.Field>
<Field.Field>
	<Field.FieldLabel for="{id}-description">{m.group_description()}</Field.FieldLabel>
	<Textarea id="{id}-description" name="description" value={group?.description ?? ''} />
</Field.Field>
