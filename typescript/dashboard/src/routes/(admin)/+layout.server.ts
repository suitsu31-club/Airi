import { shell } from '#lib/server/shell.js';
import type { LayoutServerLoad } from './$types';

/**
 * Members only: `MEMBERS_ONLY` in hooks.server.ts. Whether the member may
 * administer anything is each page's `api` call to answer
 * (`PERMISSION_DENIED`); `abilities` only hides what they may not do.
 */
export const load: LayoutServerLoad = shell;
