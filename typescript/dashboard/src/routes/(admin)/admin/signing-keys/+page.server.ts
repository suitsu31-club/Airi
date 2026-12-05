import { SigningKeyServiceDefinition, SigningKeyState } from 'app-protobuf/connection/api/signing_key';
import { attempt, required } from '#lib/server/admin.js';
import type { Actions, PageServerLoad } from './$types';

const STATES: Partial<Record<SigningKeyState, 'pending' | 'active' | 'retiring' | 'retired'>> = {
	[SigningKeyState.PENDING]: 'pending',
	[SigningKeyState.ACTIVE]: 'active',
	[SigningKeyState.RETIRING]: 'retiring',
	[SigningKeyState.RETIRED]: 'retired'
};

/** Every key that signs ID and access tokens, newest first; they stream in after the page. */
export const load: PageServerLoad = ({ locals }) => ({
	keys: required(locals.grpc.api(SigningKeyServiceDefinition).listSigningKeys({})).then(({ keys }) =>
		keys.map((key) => ({
			id: key.id,
			state: STATES[key.state] ?? null,
			createdAt: key.createdAt ?? null,
			activatedAt: key.activatedAt ?? null,
			activatesAt: key.activatesAt ?? null,
			retireAt: key.retireAt ?? null,
			retiredAt: key.retiredAt ?? null
		}))
	)
});

export const actions = {
	/** Create a pending key, unless there is one already. */
	rotate: ({ locals }) =>
		attempt(async () => {
			await locals.grpc.api(SigningKeyServiceDefinition).rotateSigningKey({});
			return { done: 'rotated' as const };
		})
} satisfies Actions;
