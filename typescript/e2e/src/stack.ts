/**
 * The stack the browser test runs against: where each part listens, and the
 * helpers that start and stop it. Nothing here collides with a development
 * stack: the database, the Redis database and the Iggy stream are the test's
 * own, on the services of `compose.test.yaml`.
 */
import { execFileSync, spawn } from 'node:child_process';
import { closeSync, mkdirSync, openSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
export const E2E = path.join(REPO, 'typescript/e2e');
export const STATE_DIR = path.join(E2E, '.state');
export const STATE_FILE = path.join(STATE_DIR, 'stack.json');

export const WEB_ORIGIN = 'http://localhost:15173';
export const ISSUER = 'http://localhost:18000';
export const GITEA = 'http://localhost:13000';
export const READYZ = 'http://127.0.0.1:18089/readyz';

const EDGE_SECRET = 'e2e-edge-secret-0123456789abcdefghij';

/** The environment of `app-server` and `manage-tool`. */
export function serverEnv(): NodeJS.ProcessEnv {
	return {
		...process.env,
		DATABASE_URL: 'postgres://airi:airi@127.0.0.1:15432/airi_e2e',
		REDIS_URL: 'redis://127.0.0.1:16379/15',
		IGGY_URL: 'iggy://iggy:iggy@127.0.0.1:18090',
		IGGY_STREAM: `airi_e2e_${Date.now()}`,
		EDGE_SECRET,
		// Webhook deliveries are signed with it; unset, their job logs an error every run.
		MAILER_SECRET_KEY: Buffer.from('e2e-mailer-secret-key-0123456789').toString('base64'),
		GRPC_API_LISTEN: '127.0.0.1:15051',
		GRPC_EDGE_LISTEN: '127.0.0.1:15052',
		HTTP_LISTEN: '127.0.0.1:18000',
		HEALTH_LISTEN: '127.0.0.1:18089'
	};
}

/** The whole environment of the dashboard: its own `.env` must not reach it. */
export function dashboardEnv(): NodeJS.ProcessEnv {
	return {
		PATH: process.env.PATH,
		ORIGIN: WEB_ORIGIN,
		HOST: '127.0.0.1',
		PORT: '15173',
		EDGE_SECRET,
		GRPC_API_URL: 'http://127.0.0.1:15051',
		GRPC_EDGE_URL: 'http://127.0.0.1:15052'
	};
}

/** What a run leaves for its tests and for the next run's cleanup. */
export interface StackState {
	pids: number[];
	enrolLink: string;
}

/** Run a command to its end; its output on success, an error carrying it on failure. */
export function run(command: string, args: string[], options: { env?: NodeJS.ProcessEnv; cwd?: string } = {}): string {
	try {
		return execFileSync(command, args, {
			cwd: options.cwd ?? REPO,
			env: options.env ?? process.env,
			encoding: 'utf8',
			stdio: ['ignore', 'pipe', 'pipe']
		});
	} catch (error) {
		const { stdout, stderr } = error as { stdout?: string; stderr?: string };
		throw new Error(`\`${command} ${args.join(' ')}\` failed:\n${stdout ?? ''}${stderr ?? ''}`);
	}
}

/** `docker compose` on one of the repository's Compose files. */
export function compose(file: string, ...args: string[]): string {
	return run('docker', ['compose', '-f', path.join(REPO, file), ...args]);
}

/** Start a process that outlives this one, logging to `.state/<log>`; its PID. */
export function start(command: string, args: string[], env: NodeJS.ProcessEnv, log: string): number {
	mkdirSync(STATE_DIR, { recursive: true });
	const out = openSync(path.join(STATE_DIR, log), 'w');
	const child = spawn(command, args, { cwd: STATE_DIR, env, detached: true, stdio: ['ignore', out, out] });
	closeSync(out);
	child.unref();
	if (child.pid === undefined) throw new Error(`could not start ${command}`);
	return child.pid;
}

/** Stop the processes of a run; the ones already gone are skipped. */
export function stop(pids: number[]): void {
	for (const pid of pids) {
		try {
			process.kill(pid);
		} catch {
			// Not running.
		}
	}
}

/** Wait until `url` answers 200. */
export async function answers(url: string, seconds: number): Promise<void> {
	const deadline = Date.now() + seconds * 1000;
	for (;;) {
		try {
			if ((await fetch(url, { redirect: 'manual' })).status === 200) return;
		} catch {
			// Not listening yet.
		}
		if (Date.now() > deadline) throw new Error(`${url} did not answer 200 within ${seconds} s`);
		await new Promise((resolve) => setTimeout(resolve, 500));
	}
}
