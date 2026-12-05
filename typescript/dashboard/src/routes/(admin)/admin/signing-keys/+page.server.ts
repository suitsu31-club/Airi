import { SigningKeyServiceDefinition, SigningKeyState } from 'app-protobuf/connection/api/signing_key';
import { attempt, required } from '#lib/server/admin.js';
import type { Actions, PageServerLoad } from './$types';

const STATES: Partial<Record<SigningKeyState, 'pending' | 'active' | 'retiring' | 'retired'>> = {
	[SigningKeyState.PENDING]: 'pending',
	[SigningKeyState.ACTIVE]: 'active',
	[SigningKeyState.RETIRING]: 'retiring',
	[SigningKeyState.RETIRED]: 'retired'
};

/** Every key that signs ID and access tokens, newest first. */
export const load: PageServerLoad = async ({ locals }) => {
	const { keys } = await required(locals.grpc.api(SigningKeyServiceDefinition).listSigningKeys({}));
	return {
		keys: keys.map((key) => ({
			id: key.id,
			state: STATES[key.state] ?? null,
			createdAt: key.createdAt ?? null,
			activatedAt: key.activatedAt ?? null,
			activatesAt: key.activatesAt ?? null,
			retireAt: key.retireAt ?? null,
			retiredAt: key.retiredAt ?? null
		}))
	};
};

export const actions = {
	/** Create a pending key, unless there is one already. */
	rotate: ({ locals }) =>
		attempt(async () => {
			await locals.grpc.api(SigningKeyServiceDefinition).rotateSigningKey({});
			return { done: 'rotated' as const };
		})
} satisfies Actions;
