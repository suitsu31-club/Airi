<script lang="ts">
	import { afterNavigate } from '$app/navigation';
	import { asset, resolve } from '$app/paths';
	import { page } from '$app/state';
	import {
		IconApps,
		IconAppWindow,
		IconBell,
		IconCloudLock,
		IconDevices,
		IconHierarchy2,
		IconHistory,
		IconId,
		IconKey,
		IconListSearch,
		IconLogin,
		IconMail,
		IconMailPlus,
		IconPlug,
		IconRobot,
		IconShieldCheck,
		IconShieldLock,
		IconUser,
		IconUserQuestion,
		IconUsers,
		IconUsersGroup,
		IconWebhook,
		IconWorld
	} from '@tabler/icons-svelte';
	import { canOpen, type Abilities, type AdminSection } from '#lib/abilities.js';
	import NavUser from '#lib/components/nav-user.svelte';
	import * as Sidebar from '#lib/components/ui/sidebar/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/**
	 * The navigation of a members-only page: the member's own pages, their
	 * connections, then the organization and administration pages they may open.
	 */
	let { memberName, abilities, unread }: { memberName: string; abilities: Abilities; unread: number } = $props();

	// On a phone the sidebar covers the page: close it once a link is followed.
	const sidebar = Sidebar.useSidebar();
	afterNavigate(() => sidebar.setOpenMobile(false));

	interface Link {
		href: string;
		label: string;
		icon: typeof IconUser;
		/** A count to show beside the link, when above zero. */
		badge?: number;
	}

	const home = resolve('/(account)/account');

	const personal: Link[] = $derived([
		{ href: home, label: m.account_title(), icon: IconUser },
		{ href: resolve('/(account)/account/security'), label: m.security_title(), icon: IconShieldCheck },
		{ href: resolve('/(account)/account/sessions'), label: m.sessions_title(), icon: IconDevices },
		{ href: resolve('/(account)/account/groups'), label: m.groups_title(), icon: IconUsersGroup },
		{
			href: resolve('/(account)/account/notifications'),
			label: m.notifications_title(),
			icon: IconBell,
			badge: unread
		},
		{ href: resolve('/(account)/account/activity'), label: m.activity_title(), icon: IconHistory },
		{ href: resolve('/(account)/account/member-number'), label: m.member_number_title(), icon: IconId }
	]);

	type AdminLink = Link & { section: AdminSection };

	/** The admin pages of a group the member may open. */
	function open(links: AdminLink[]): Link[] {
		return links.filter((link) => canOpen(abilities, link.section));
	}

	const connection: Link[] = $derived([
		{ href: resolve('/(account)/account/apps'), label: m.nav_my_apps(), icon: IconApps },
		...open([
			{
				section: 'applications',
				href: resolve('/(admin)/admin/applications'),
				label: m.admin_applications(),
				icon: IconPlug
			},
			{ section: 'access', href: resolve('/(admin)/admin/access'), label: m.admin_access(), icon: IconAppWindow },
			{
				section: 'service-accounts',
				href: resolve('/(admin)/admin/service-accounts'),
				label: m.admin_service_accounts(),
				icon: IconRobot
			},
			{
				section: 'upstream',
				href: resolve('/(admin)/admin/upstream'),
				label: m.admin_upstream(),
				icon: IconCloudLock
			},
			{ section: 'webhooks', href: resolve('/(admin)/admin/webhooks'), label: m.admin_webhooks(), icon: IconWebhook },
			{
				section: 'signing-keys',
				href: resolve('/(admin)/admin/signing-keys'),
				label: m.admin_signing_keys(),
				icon: IconKey
			}
		])
	]);

	const organization: Link[] = $derived(
		open([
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
			}
		])
	);

	const administration: Link[] = $derived(
		open([
			{ section: 'site', href: resolve('/(admin)/admin/site'), label: m.admin_site(), icon: IconWorld },
			{ section: 'mail', href: resolve('/(admin)/admin/mail'), label: m.admin_mail(), icon: IconMail },
			{ section: 'sign-in', href: resolve('/(admin)/admin/sign-in'), label: m.admin_sign_in(), icon: IconLogin },
			{ section: 'audit', href: resolve('/(admin)/admin/audit'), label: m.admin_audit(), icon: IconListSearch }
		])
	);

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
				{#if link.badge}
					<Sidebar.MenuBadge>{link.badge}</Sidebar.MenuBadge>
				{/if}
			</Sidebar.MenuItem>
		{/each}
	</Sidebar.Menu>
{/snippet}

{#snippet group(label: string, items: Link[])}
	{#if items.length > 0}
		<Sidebar.Group>
			<Sidebar.GroupLabel>{label}</Sidebar.GroupLabel>
			<Sidebar.GroupContent>{@render links(items)}</Sidebar.GroupContent>
		</Sidebar.Group>
	{/if}
{/snippet}

<Sidebar.Root>
	<Sidebar.Header>
		<a href={home} class="flex items-center gap-2 px-2 py-1 font-semibold">
			<img src={asset('logo.svg')} alt="" class="size-6 shrink-0" />
			<span class="truncate">{page.data.site.name}</span>
		</a>
	</Sidebar.Header>
	<Sidebar.Content>
		{@render group(m.nav_personal(), personal)}
		{@render group(m.nav_connection(), connection)}
		{@render group(m.nav_organization(), organization)}
		{@render group(m.nav_admin(), administration)}
	</Sidebar.Content>
	<Sidebar.Footer>
		<NavUser {memberName} />
	</Sidebar.Footer>
	<Sidebar.Rail />
</Sidebar.Root>
