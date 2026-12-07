import { defineConfig, devices } from '@playwright/test';
import { WEB_ORIGIN } from './src/stack.js';

/** The browser test: one worker against one stack, started by the global setup. */
export default defineConfig({
	testDir: 'tests',
	workers: 1,
	fullyParallel: false,
	retries: 0,
	timeout: 300_000,
	globalSetup: './src/global-setup.ts',
	globalTeardown: './src/global-teardown.ts',
	reporter: [['list'], ['html', { open: 'never' }]],
	use: {
		baseURL: WEB_ORIGIN,
		locale: 'en-US',
		timezoneId: 'UTC',
		trace: 'retain-on-failure',
		// A system Chromium, where Playwright's own cannot run (NixOS).
		launchOptions: { executablePath: process.env.E2E_CHROMIUM || undefined }
	},
	projects: [{ name: 'chromium', use: { ...devices['Desktop Chrome'] } }]
});
