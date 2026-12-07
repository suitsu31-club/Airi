/** Gitea, the relying party: registering Airi as its sign-in source, and reading who is signed in. */
import type { BrowserContext, Page } from '@playwright/test';
import { compose, GITEA, ISSUER } from './stack.js';

/** Where Gitea starts a sign-in through Airi. */
export const SIGN_IN = `${GITEA}/user/oauth2/airi`;
/** Where Airi sends the browser back to. */
export const REDIRECT_URI = `${GITEA}/user/oauth2/airi/callback`;

/** Add Airi as the OpenID Connect source `airi`. */
export function addOidcSource(clientId: string, clientSecret: string): void {
	compose(
		'typescript/e2e/compose.yaml',
		...['exec', '-T', 'gitea', 'gitea', 'admin', 'auth', 'add-oauth'],
		...['--name', 'airi', '--provider', 'openidConnect', '--key', clientId, '--secret', clientSecret],
		...['--auto-discover-url', `${ISSUER}/.well-known/openid-configuration`],
		...['--scopes', 'openid profile email']
	);
}

/** The username Gitea knows the browser as; `null` when it is signed out. */
export async function signedInAs(page: Page): Promise<string | null> {
	// The API takes no browser session; the settings page does, and sends a
	// signed-out browser to the sign-in page.
	const response = await page.request.get(`${GITEA}/user/settings`, { maxRedirects: 0 });
	if (response.status() !== 200) return null;
	const input = (await response.text()).match(/<input\b[^>]*\bname="name"[^>]*>/)?.[0];
	const username = input?.match(/\bvalue="([^"]*)"/)?.[1];
	if (username === undefined) throw new Error("Gitea's settings page shows no username");
	return username;
}

/** End the Gitea session, leaving Airi's. */
export async function signOutOfGitea(context: BrowserContext): Promise<void> {
	await context.clearCookies({ name: 'i_like_gitea' });
}
