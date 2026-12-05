import { shell } from '#lib/server/shell.js';
import type { LayoutServerLoad } from './$types';

/** Members only: `MEMBERS_ONLY` in hooks.server.ts. */
export const load: LayoutServerLoad = shell;
