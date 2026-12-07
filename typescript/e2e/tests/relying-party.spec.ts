/**
 * An invited member signs in to a real relying party with a passkey, and
 * its access follows its group membership, to the membership's end date.
 * Nothing is mailed: the administrator passes every link on.
 */
import { readFileSync } from 'node:fs';
import { expect, test } from '@playwright/test';
import { addOidcSource, REDIRECT_URI, SIGN_IN, signedInAs, signOutOfGitea } from '../src/gitea.js';
import {
	addAuthenticator,
	addGroupMember,
	admitGroup,
	createGroup,
	createOidcApplication,
	endMembershipAt,
	enrolWithPasskey,
	enrolWithPassword,
	inviteMember,
	signInWithPasskey,
	signOut
} from '../src/pages.js';
import { GITEA, STATE_FILE, WEB_ORIGIN, type StackState } from '../src/stack.js';

test('an invited member signs in to Gitea with a passkey, while its group admits it', async ({ browser }) => {
	const { enrolLink } = JSON.parse(readFileSync(STATE_FILE, 'utf8')) as StackState;
	const admin = await (await browser.newContext()).newPage();
	const memberContext = await browser.newContext();
	const member = await memberContext.newPage();
	await addAuthenticator(member);
	let group = '';
	let invitation = '';

	await test.step('the administrator enrols through the bootstrap link', async () => {
		await enrolWithPassword(admin, enrolLink, 'correct horse battery staple');
	});

	await test.step('creates a group', async () => {
		group = await createGroup(admin, 'Engineers', 'engineers');
	});

	await test.step('registers Gitea, admitting the group', async () => {
		const gitea = await createOidcApplication(admin, {
			name: 'Gitea',
			redirectUri: REDIRECT_URI,
			scopes: ['profile', 'email'],
			consentPolicy: 'explicit',
			// Gitea sends no PKCE for an OpenID Connect source.
			requirePkce: false
		});
		await admitGroup(admin, gitea.id, 'Engineers');
		addOidcSource(gitea.clientId, gitea.clientSecret);
	});

	await test.step('invites a member', async () => {
		invitation = await inviteMember(admin, { email: 'mio@example.com', username: 'mio', displayName: 'Mio' });
	});

	await test.step('the member accepts and enrols a passkey', async () => {
		await enrolWithPasskey(member, invitation);
	});

	await test.step('outside the group, the member is refused', async () => {
		await member.goto(SIGN_IN);
		await member.waitForURL(`${WEB_ORIGIN}/oauth/denied**`);
		await expect(member.getByText("You don't have access to Gitea")).toBeVisible();
	});

	await test.step('the administrator adds the member to the group', async () => {
		await addGroupMember(admin, group, 'mio');
	});

	await test.step('the member consents and is signed in to Gitea', async () => {
		await member.goto(SIGN_IN);
		await expect(member.getByText('Gitea wants to access your account')).toBeVisible();
		await member.getByRole('button', { name: 'Allow' }).click();
		await member.waitForURL(`${GITEA}/`);
		expect(await signedInAs(member)).toBe('mio');
	});

	await test.step('signed out of both, the passkey signs the member in again, without consent', async () => {
		await signOutOfGitea(memberContext);
		await signOut(member, 'Mio');
		expect(await signedInAs(member)).toBeNull();
		await member.goto(SIGN_IN);
		await member.waitForURL(`${WEB_ORIGIN}/sign-in**`);
		await signInWithPasskey(member);
		await member.waitForURL(`${GITEA}/`);
		expect(await signedInAs(member)).toBe('mio');
	});

	await test.step('access ends with the membership', async () => {
		// The start of the next minute, plus one: far enough ahead to be saved in time.
		const until = new Date((Math.floor(Date.now() / 60_000) + 2) * 60_000);
		await endMembershipAt(admin, group, 'mio', until);
		await signOutOfGitea(memberContext);
		await member.waitForTimeout(Math.max(0, until.getTime() + 2000 - Date.now()));
		await member.goto(SIGN_IN);
		await member.waitForURL(`${WEB_ORIGIN}/oauth/denied**`);
		expect(await signedInAs(member)).toBeNull();
	});

	await test.step('the member signs out of Airi', async () => {
		await signOut(member, 'Mio');
	});
});
