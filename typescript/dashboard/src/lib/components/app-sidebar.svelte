<script lang="ts">
	import { afterNavigate } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import {
		IconAppWindow,
		IconHierarchy2,
		IconMailPlus,
		IconShieldLock,
		IconUser,
		IconUserQuestion,
		IconUsers,
		IconUsersGroup
	} from '@tabler/icons-svelte';
	import { canOpen, type Abilities, type AdminSection } from '#lib/abilities.js';
	import * as Sidebar from '#lib/components/ui/sidebar/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/** The navigation of a members-only page: the member's own pages, then what they may administer. */
	let { memberName, abilities }: { memberName: string; abilities: Abilities } = $props();

	// On a phone the sidebar covers the page: close it once a link is followed.
	const sidebar = Sidebar.useSidebar();
	afterNavigate(() => sidebar.setOpenMobile(false));

	interface Link {
		href: string;
		label: string;
		icon: typeof IconUser;
	}

	const home = resolve('/(account)/account');

	const account: Link[] = $derived([
		{ href: home, label: m.account_title(), icon: IconUser },
		{ href: resolve('/(account)/account/groups'), label: m.groups_title(), icon: IconUsersGroup }
	]);

	const sections: (Link & { section: AdminSection })[] = $derived([
		{ section: 'members', href: resolve('/(admin)/admin/members'), label: m.admin_members(), icon: IconUsers },
		{ section: 'groups', href: resolve('/(admin)/admin/groups'), label: m.admin_groups(), icon: IconHierarchy2 },
		{ section: 'roles', href: resolve('/(admin)/admin/roles'), label: m.admin_roles(), icon: IconShieldLock },
		{
			section: 'invitations',
			href: resolve('/(admin)/admin/invitations'),
			label: m.admin_invitations(),
			icon: IconMailPlus
		},
		{
			section: 'join-requests',
			href: resolve('/(admin)/admin/join-requests'),
			label: m.admin_join_requests(),
			icon: IconUserQuestion
		},
		{ section: 'access', href: resolve('/(admin)/admin/access'), label: m.admin_access(), icon: IconAppWindow }
	]);
	const admin = $derived(sections.filter((link) => canOpen(abilities, link.section)));

	/** A link is current on its page and the pages under it; the account page only on itself. */
	function current(href: string): boolean {
		const path = page.url.pathname;
		return href === home ? path === href : path === href || path.startsWith(`${href}/`);
	}
</script>

{#snippet links(items: Link[])}
	<Sidebar.Menu>
		{#each items as link (link.href)}
			<Sidebar.MenuItem>
				<Sidebar.MenuButton isActive={current(link.href)}>
					{#snippet child({ props })}
						<a href={link.href} aria-current={current(link.href) ? 'page' : undefined} {...props}>
							<link.icon />
							<span>{link.label}</span>
						</a>
					{/snippet}
				</Sidebar.MenuButton>
			</Sidebar.MenuItem>
		{/each}
	</Sidebar.Menu>
{/snippet}

<Sidebar.Root>
	<Sidebar.Header>
		<a href={home} class="truncate px-2 py-1 font-semibold">{page.data.site.name}</a>
	</Sidebar.Header>
	<Sidebar.Content>
		<Sidebar.Group>
			<Sidebar.GroupLabel>{m.nav_account()}</Sidebar.GroupLabel>
			<Sidebar.GroupContent>{@render links(account)}</Sidebar.GroupContent>
		</Sidebar.Group>
		{#if admin.length > 0}
			<Sidebar.Group>
				<Sidebar.GroupLabel>{m.nav_admin()}</Sidebar.GroupLabel>
				<Sidebar.GroupContent>{@render links(admin)}</Sidebar.GroupContent>
			</Sidebar.Group>
		{/if}
	</Sidebar.Content>
	<Sidebar.Footer>
		<p class="truncate px-2 py-1 text-sm text-muted-foreground">{memberName}</p>
	</Sidebar.Footer>
	<Sidebar.Rail />
</Sidebar.Root>
