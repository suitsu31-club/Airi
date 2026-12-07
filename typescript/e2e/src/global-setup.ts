/** Starts the stack of `stack.ts` from empty, and leaves the bootstrap enrolment link for the test. */
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import {
	answers,
	compose,
	dashboardEnv,
	GITEA,
	ISSUER,
	READYZ,
	REPO,
	run,
	serverEnv,
	start,
	STATE_DIR,
	STATE_FILE,
	stop,
	WEB_ORIGIN,
	type StackState
} from './stack.js';

const APP_SERVER = path.join(REPO, 'target/debug/app-server');
const MANAGE_TOOL = path.join(REPO, 'target/debug/manage-tool');
const DASHBOARD = path.join(REPO, 'typescript/dashboard/build/index.js');

export default async function globalSetup(): Promise<void> {
	// What a previous run left behind.
	if (existsSync(STATE_FILE)) stop((JSON.parse(readFileSync(STATE_FILE, 'utf8')) as StackState).pids);
	for (const [file, build] of [
		[APP_SERVER, 'SQLX_OFFLINE=true cargo build -p app-server -p manage-tool'],
		[MANAGE_TOOL, 'SQLX_OFFLINE=true cargo build -p app-server -p manage-tool'],
		[DASHBOARD, '(cd typescript/dashboard && bun --bun run build)']
	] as const) {
		if (!existsSync(file)) throw new Error(`${file} is missing; build it first, from the repository root: ${build}`);
	}
	mkdirSync(STATE_DIR, { recursive: true });

	compose(
		'compose.test.yaml',
		...['exec', '-T', 'postgres', 'psql', '-U', 'airi', '-d', 'airi', '-v', 'ON_ERROR_STOP=1'],
		...['-c', 'DROP DATABASE IF EXISTS airi_e2e WITH (FORCE)', '-c', 'CREATE DATABASE airi_e2e']
	);
	compose('compose.test.yaml', 'exec', '-T', 'redis', 'redis-cli', '-n', '15', 'FLUSHDB');

	const env = serverEnv();
	const manage = (...args: string[]) => run(MANAGE_TOOL, args, { env });
	manage('migrate', 'up');
	manage('config', 'seed');
	manage('config', 'set', '@base/site_metadata', JSON.stringify({ web_origin: WEB_ORIGIN }));
	manage('config', 'set', '@connection/application_connection', JSON.stringify({ issuer: ISSUER }));
	manage('iggy', 'provision');
	manage('permissions', 'sync');

	const pids = [start(APP_SERVER, [], env, 'app-server.log')];
	// Written before anything else can fail, so the next run or the teardown stops them.
	const save = (enrolLink: string) => writeFileSync(STATE_FILE, JSON.stringify({ pids, enrolLink } satisfies StackState));
	save('');
	await answers(READYZ, 60);
	pids.push(start('bun', [DASHBOARD], dashboardEnv(), 'dashboard.log'));
	save('');
	await answers('http://127.0.0.1:15173/sign-in', 60);

	compose('typescript/e2e/compose.yaml', 'up', '-d', '--force-recreate', '--renew-anon-volumes');
	await answers(`${GITEA.replace('localhost', '127.0.0.1')}/api/healthz`, 120);

	const created = manage('admin', 'create', '--username', 'admin', '--display-name', 'Admin');
	const enrolLink = created.split('\n').find((line) => line.startsWith(`${WEB_ORIGIN}/enrol/link/`));
	if (enrolLink === undefined) throw new Error(`manage-tool admin create printed no enrolment link:\n${created}`);
	save(enrolLink.trim());
}
