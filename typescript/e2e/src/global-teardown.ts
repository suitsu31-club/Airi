/** Stops what `global-setup.ts` started. */
import { existsSync, readFileSync } from 'node:fs';
import { compose, STATE_FILE, stop, type StackState } from './stack.js';

export default function globalTeardown(): void {
	if (existsSync(STATE_FILE)) stop((JSON.parse(readFileSync(STATE_FILE, 'utf8')) as StackState).pids);
	compose('typescript/e2e/compose.yaml', 'down', '--volumes');
}
