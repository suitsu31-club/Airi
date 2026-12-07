<script lang="ts">
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/** Whether a webhook endpoint is enabled, and whether failing deliveries disabled it. */
	let { enabled, disabledAt }: { enabled: boolean; disabledAt: Date | null } = $props();
</script>

{#if enabled}
	<Badge variant="secondary">{m.webhook_state_enabled()}</Badge>
{:else if disabledAt !== null}
	<Badge variant="destructive">{m.webhook_state_failing()}</Badge>
{:else}
	<Badge variant="outline">{m.webhook_state_disabled()}</Badge>
{/if}
