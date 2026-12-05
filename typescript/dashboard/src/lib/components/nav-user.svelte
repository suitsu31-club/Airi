<script lang="ts">
	import { resolve } from '$app/paths';
	import { IconLogout, IconSelector, IconSunMoon, IconUser, IconUserCircle } from '@tabler/icons-svelte';
	import { userPrefersMode } from 'mode-watcher';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.js';
	import * as Sidebar from '#lib/components/ui/sidebar/index.js';
	import { m } from '#lib/paraglide/messages.js';

	/** The signed-in member at the foot of the sidebar: a menu to their page, the colour theme, and signing out. */
	let { memberName }: { memberName: string } = $props();

	const sidebar = Sidebar.useSidebar();
	let signOut: HTMLFormElement;
</script>

<form bind:this={signOut} method="POST" action={resolve('/sign-out')} class="hidden"></form>

<Sidebar.Menu>
	<Sidebar.MenuItem>
		<DropdownMenu.Root>
			<DropdownMenu.Trigger>
				{#snippet child({ props })}
					<Sidebar.MenuButton
						{...props}
						size="lg"
						class="data-[state=open]:bg-sidebar-accent data-[state=open]:text-sidebar-accent-foreground"
					>
						<IconUserCircle />
						<span class="flex-1 truncate font-medium">{memberName}</span>
						<IconSelector />
					</Sidebar.MenuButton>
				{/snippet}
			</DropdownMenu.Trigger>
			<DropdownMenu.Content
				class="w-(--bits-dropdown-menu-anchor-width) min-w-56"
				side={sidebar.isMobile ? 'bottom' : 'right'}
				align="end"
				sideOffset={4}
			>
				<DropdownMenu.Group>
					<DropdownMenu.Label class="truncate">{memberName}</DropdownMenu.Label>
				</DropdownMenu.Group>
				<DropdownMenu.Separator />
				<DropdownMenu.Group>
					<DropdownMenu.Item>
						{#snippet child({ props })}
							<a href={resolve('/(account)/account')} {...props}>
								<IconUser />
								{m.nav_my_page()}
							</a>
						{/snippet}
					</DropdownMenu.Item>
					<DropdownMenu.Sub>
						<DropdownMenu.SubTrigger>
							<IconSunMoon />
							{m.nav_theme()}
						</DropdownMenu.SubTrigger>
						<DropdownMenu.SubContent>
							<DropdownMenu.RadioGroup bind:value={userPrefersMode.current}>
								<DropdownMenu.RadioItem value="light">{m.nav_theme_light()}</DropdownMenu.RadioItem>
								<DropdownMenu.RadioItem value="dark">{m.nav_theme_dark()}</DropdownMenu.RadioItem>
								<DropdownMenu.RadioItem value="system">{m.nav_theme_system()}</DropdownMenu.RadioItem>
							</DropdownMenu.RadioGroup>
						</DropdownMenu.SubContent>
					</DropdownMenu.Sub>
				</DropdownMenu.Group>
				<DropdownMenu.Separator />
				<DropdownMenu.Group>
					<DropdownMenu.Item onSelect={() => signOut.requestSubmit()}>
						<IconLogout />
						{m.nav_sign_out()}
					</DropdownMenu.Item>
				</DropdownMenu.Group>
			</DropdownMenu.Content>
		</DropdownMenu.Root>
	</Sidebar.MenuItem>
</Sidebar.Menu>
