/**
 * What a person does on the dashboard's pages, by the pages' own ids and
 * English texts. Shared by the relying-party test and the conformance
 * suite's seeding.
 */
import { expect, type Page } from '@playwright/test';

/** Dialogs, pickers and passkey buttons work once the page is hydrated. */
export async function hydrated(page: Page): Promise<void> {
	await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
}

/** Follow an enrolment link and set a password; ends on the account page. */
export async function enrolWithPassword(page: Page, link: string, password: string): Promise<void> {
	await page.goto(link);
	await page.getByRole('button', { name: 'Continue' }).click();
	await page.waitForURL('**/enrol');
	await page.locator('#password').fill(password);
	await page.locator('#confirm').fill(password);
	await page.getByRole('button', { name: 'Set password' }).click();
	await page.waitForURL('**/account');
}

/** Give the page a platform authenticator that answers every passkey ceremony. */
export async function addAuthenticator(page: Page): Promise<void> {
	const cdp = await page.context().newCDPSession(page);
	await cdp.send('WebAuthn.enable');
	await cdp.send('WebAuthn.addVirtualAuthenticator', {
		options: {
			protocol: 'ctap2',
			transport: 'internal',
			hasResidentKey: true,
			hasUserVerification: true,
			isUserVerified: true,
			automaticPresenceSimulation: true
		}
	});
}

/** Accept an invitation and enrol a passkey; ends on the account page. */
export async function enrolWithPasskey(page: Page, link: string): Promise<void> {
	await page.goto(link);
	await page.getByRole('button', { name: 'Accept' }).click();
	await page.waitForURL('**/enrol');
	await hydrated(page);
	await page.getByRole('button', { name: 'Create a passkey' }).click();
	await page.waitForURL('**/account');
}

/** On the sign-in page: sign in with the passkey. The caller waits for where it leads. */
export async function signInWithPasskey(page: Page): Promise<void> {
	await hydrated(page);
	// The autofill ceremony may finish on its own before the button is used.
	const button = page.getByRole('button', { name: 'Sign in with a passkey' });
	await Promise.race([button.click(), page.waitForURL((url) => url.pathname !== '/sign-in')]).catch(() => {
		// The page left while the click was on its way.
	});
}

/** Create a top-level group; its ID. */
export async function createGroup(page: Page, name: string, slug: string): Promise<string> {
	await page.goto('/admin/groups');
	await hydrated(page);
	await page.getByRole('button', { name: 'Create group' }).click();
	const dialog = page.getByRole('dialog');
	await dialog.locator('#create-name').fill(name);
	await dialog.locator('#create-slug').fill(slug);
	await dialog.locator('button[type="submit"]').click();
	await page.waitForURL(/\/admin\/groups\/[0-9a-f-]{36}$/);
	return new URL(page.url()).pathname.split('/').at(-1) as string;
}

export interface OidcApplication {
	name: string;
	redirectUri: string;
	/** Beyond `openid`. */
	scopes: string[];
	consentPolicy: 'explicit' | 'first_party';
	requirePkce: boolean;
}

/** Register a confidential OIDC application; its ID and credentials, shown once. */
export async function createOidcApplication(
	page: Page,
	application: OidcApplication
): Promise<{ id: string; clientId: string; clientSecret: string }> {
	await page.goto('/admin/applications/new');
	await hydrated(page);
	await page.locator('#application-name').fill(application.name);
	await page.locator('#application-redirect-uris').fill(application.redirectUri);
	for (const scope of application.scopes) await page.locator(`#application-scope-${scope}`).check();
	await page.locator('#application-consent-policy').click();
	await page.locator(`[role="option"][data-value="${application.consentPolicy}"]`).click();
	await page.locator('#application-require-pkce').setChecked(application.requirePkce);
	await page.getByRole('button', { name: 'Create application' }).click();
	const clientId = await page.locator('#created-client-id').inputValue();
	const clientSecret = await page.locator('#created-client-secret').inputValue();
	// The application's own ID is in the links to its pages.
	const access = await page.locator('a[href*="/admin/access/"]').getAttribute('href');
	const id = access?.split('/').at(-1);
	if (!id) throw new Error('the created application shows no link to its access rule');
	return { id, clientId, clientSecret };
}

/** Admit a group to an application. */
export async function admitGroup(page: Page, applicationId: string, groupName: string): Promise<void> {
	await page.goto(`/admin/access/${applicationId}`);
	await hydrated(page);
	await page.getByRole('button', { name: 'Add group' }).click();
	await page.getByRole('dialog', { name: 'Choose a group' }).getByText(groupName, { exact: true }).click();
	await page.getByRole('button', { name: 'Save', exact: true }).click();
	await expect(page.getByText('The access rule is saved.')).toBeVisible();
}

/** Invite one person; the invitation link. */
export async function inviteMember(
	page: Page,
	member: { email: string; username: string; displayName: string }
): Promise<string> {
	await page.goto('/admin/invitations/new');
	await hydrated(page);
	const form = page.locator('form[action$="/individual"]');
	await form.locator('#email').fill(member.email);
	await form.locator('#username').fill(member.username);
	await form.locator('#display_name').fill(member.displayName);
	await form.getByRole('button', { name: 'Create invitation' }).click();
	return page.getByLabel('Invitation link').inputValue();
}

/** Add a member to a group, with no dates. */
export async function addGroupMember(page: Page, groupId: string, username: string): Promise<void> {
	await page.goto(`/admin/groups/${groupId}/members`);
	await hydrated(page);
	await page.getByRole('button', { name: 'Add member' }).click();
	const dialog = page.getByRole('dialog');
	await dialog.locator('#add-username').fill(username);
	await dialog.locator('button[type="submit"]').click();
	await expect(page.getByRole('row').filter({ hasText: username })).toBeVisible();
}

/** End a member's membership of a group at `until` (a whole minute). */
export async function endMembershipAt(page: Page, groupId: string, username: string, until: Date): Promise<void> {
	await page.goto(`/admin/groups/${groupId}/members`);
	await hydrated(page);
	await page.getByRole('row').filter({ hasText: username }).getByRole('button', { name: 'Change dates' }).click();
	// The date picker's calendar is a dialog too.
	const dialog = page.locator('[data-slot="dialog-content"]');
	const iso = until.toISOString();
	await dialog.locator('#window-0-until').click();
	await page.locator(`[data-bits-day][data-value="${iso.slice(0, 10)}"]`).click();
	await dialog.getByLabel('Time (UTC)').last().fill(iso.slice(11, 16));
	await dialog.getByRole('button', { name: 'Save', exact: true }).click();
	await expect(dialog).toBeHidden();
}

/** Sign out of Airi through the sidebar's menu. */
export async function signOut(page: Page, displayName: string): Promise<void> {
	await page.goto('/account');
	await hydrated(page);
	await page.getByRole('button', { name: displayName }).click();
	await page.getByRole('menuitem', { name: 'Sign out' }).click();
	await page.waitForURL('**/sign-in');
}
