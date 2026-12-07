/**
 * Prepares Airi for the OpenID conformance suite: the administrator enrols
 * with the password the suite signs in with, and registers the suite's
 * three clients. The administrator created the applications, so their
 * access rules admit it as owner.
 */
import { readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { test } from '@playwright/test';
import { createOidcApplication, enrolWithPassword } from '../src/pages.js';
import { REPO } from '../src/stack.js';

const CONFORMANCE = path.join(REPO, 'conformance');

test('the suite has a user to sign in as, and its clients', async ({ page }) => {
	const link = process.env.ENROL_LINK;
	if (!link) throw new Error('ENROL_LINK is not set: conformance/run.sh passes the bootstrap enrolment link');
	await enrolWithPassword(page, link, 'conformance-suite-password');

	let config = readFileSync(path.join(CONFORMANCE, 'config.template.json'), 'utf8');
	for (const [name, key] of [
		['Conformance', 'client'],
		['Conformance 2', 'client2'],
		['Conformance post', 'post']
	] as const) {
		const { clientId, clientSecret } = await createOidcApplication(page, {
			name,
			redirectUri: 'https://localhost.emobix.co.uk:8443/test/a/airi/callback',
			scopes: ['profile', 'email', 'offline_access'],
			consentPolicy: 'first_party',
			// The suite's Basic OP plan sends no PKCE.
			requirePkce: false
		});
		config = config.replace(`{{${key}_id}}`, clientId).replace(`{{${key}_secret}}`, clientSecret);
	}
	writeFileSync(path.join(CONFORMANCE, 'config.json'), config);
});
