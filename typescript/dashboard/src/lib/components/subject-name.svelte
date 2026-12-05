<script lang="ts">
	import { resolve } from '$app/paths';
	import type { SubjectView } from '#lib/admin.js';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/** A member, linked to its admin page, or a service account. */
	let { subject }: { subject: SubjectView | null } = $props();
</script>

{#if subject === null}
	<span class="text-muted-foreground">{m.subject_gone()}</span>
{:else if subject.kind === 'member'}
	<a href={resolve('/(admin)/admin/members/[id]', { id: subject.id })} class="font-medium underline-offset-4 hover:underline">
		{subject.name}
	</a>
{:else}
	<span class="inline-flex items-center gap-2">
		<span class="font-medium">{subject.name}</span>
		<Badge variant="outline">{m.subject_service_account()}</Badge>
	</span>
{/if}
