import { defineConfig } from '@playwright/test';

/**
 * Seeds the stack of `conformance/run.sh` for the OpenID conformance suite:
 * the user it signs in as and the clients it uses. The stack is already up.
 */
export default defineConfig({
	testDir: 'conformance',
	workers: 1,
	timeout: 120_000,
	reporter: [['list']],
	use: {
		baseURL: 'https://airi.test:9443',
		// Caddy's own certificate authority signs the origin.
		ignoreHTTPSErrors: true,
		locale: 'en-US',
		timezoneId: 'UTC',
		launchOptions: {
			executablePath: process.env.E2E_CHROMIUM || undefined,
			args: ['--host-resolver-rules=MAP airi.test 127.0.0.1']
		}
	}
});
