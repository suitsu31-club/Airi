import { memberName } from '#lib/server/session.js';
import type { LayoutServerLoad } from './$types';

/**
 * Members only: `MEMBERS_ONLY` in hooks.server.ts. Whether the member may
 * administer anything is each page's `api` call to answer
 * (`PERMISSION_DENIED`), not this layout's.
 */
export const load: LayoutServerLoad = ({ locals }) => ({ memberName: memberName(locals) });
