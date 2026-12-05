import { memberName } from '#lib/server/session.js';
import type { LayoutServerLoad } from './$types';

/** Members only: `MEMBERS_ONLY` in hooks.server.ts. */
export const load: LayoutServerLoad = ({ locals }) => ({ memberName: memberName(locals) });
