<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { Abilities } from '#lib/abilities.js';
	import AppSidebar from '#lib/components/app-sidebar.svelte';
	import * as Sidebar from '#lib/components/ui/sidebar/index.js';

	/** The frame of a members-only page: the sidebar, and the page beside it. */
	let {
		memberName,
		abilities,
		unread,
		sidebarOpen,
		children
	}: { memberName: string; abilities: Abilities; unread: number; sidebarOpen: boolean; children: Snippet } =
		$props();
</script>

<Sidebar.Provider open={sidebarOpen}>
	<AppSidebar {memberName} {abilities} {unread} />
	<Sidebar.Inset>
		<header class="flex h-12 items-center border-b px-4">
			<Sidebar.Trigger />
		</header>
		<main class="mx-auto w-full max-w-5xl flex-1 px-6 py-8">
			{@render children()}
		</main>
	</Sidebar.Inset>
</Sidebar.Provider>
