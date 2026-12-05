<script lang="ts">
	import type { MemberStateName } from '#lib/admin.js';
	import { Badge, type BadgeVariant } from '#lib/components/ui/badge/index.js';
	import { m } from '#lib/paraglide/messages.js';

	let { state }: { state: MemberStateName | null } = $props();

	const LABELS = {
		invited: m.member_state_invited,
		active: m.member_state_active,
		suspended: m.member_state_suspended,
		deleted: m.member_state_deleted
	};
	const VARIANTS: Record<MemberStateName, BadgeVariant> = {
		invited: 'secondary',
		active: 'default',
		suspended: 'destructive',
		deleted: 'outline'
	};
</script>

{#if state !== null}
	<Badge variant={VARIANTS[state]}>{LABELS[state]()}</Badge>
{/if}
