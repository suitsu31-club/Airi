<script lang="ts">
	import * as Field from '#lib/components/ui/field/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/** The `username` field naming a member (`memberByUsername` in `#lib/server/admin.ts`). */
	let { id }: { id: string } = $props();
</script>

<Field.Field>
	<Field.FieldLabel for={id}>{m.members_username()}</Field.FieldLabel>
	<Input {id} name="username" autocomplete="off" autocapitalize="none" spellcheck="false" required />
</Field.Field>
