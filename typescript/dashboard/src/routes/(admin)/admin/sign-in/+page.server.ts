import { fail, type ActionFailure } from '@sveltejs/kit';
import { AuthMethod } from 'app-protobuf/auth/api/session';
import { SignInSettingsServiceDefinition } from 'app-protobuf/auth/api/sign_in_settings';
import { RoleServiceDefinition, Scope } from 'app-protobuf/membership/api/role';
import { ClientError, Status } from 'grpc-client';
import type { FormError } from '#lib/form-error.js';
import { allowed, refused, required } from '#lib/server/admin.js';
import { field } from '#lib/server/sign-in.js';
import type { Actions, PageServerLoad } from './$types';

/** The methods a policy may list, in the order the page shows them. */
const METHODS = {
	password: AuthMethod.PASSWORD,
	totp: AuthMethod.TOTP,
	recovery_code: AuthMethod.RECOVERY_CODE,
	passkey: AuthMethod.PASSKEY,
	email_code: AuthMethod.EMAIL_CODE,
	magic_link: AuthMethod.MAGIC_LINK,
	upstream: AuthMethod.UPSTREAM
} as const;

type MethodName = keyof typeof METHODS;

const HOUR = 3600;

/** The failure of a settings form app-server refused: INVALID_ARGUMENT is a bad value. */
function refusedForm(e: unknown): ActionFailure<FormError> {
	if (e instanceof ClientError && e.code === Status.INVALID_ARGUMENT) return fail(400, { error: 'invalid' });
	return refused(e);
}

/**
 * The sign-in policy and session lifetimes. The organization roles to pick
 * for a second factor need `membership.roles.read`: `null` without it.
 */
export const load: PageServerLoad = async ({ locals }) => {
	const [settings, roleList] = await Promise.all([
		required(locals.grpc.api(SignInSettingsServiceDefinition).getSignInSettings({})),
		allowed(locals.grpc.api(RoleServiceDefinition).listRoles({}))
	]);
	const policy = settings.policy;
	const listed = policy?.methods ?? [];
	return {
		methods: Object.keys(METHODS) as MethodName[],
		policy: {
			permitRootSignIn: policy?.permitRootSignIn ?? false,
			methods: (Object.keys(METHODS) as MethodName[]).filter((name) => listed.includes(METHODS[name])),
			requireSecondFactor: policy?.requireSecondFactor ?? false,
			secondFactorRoleIds: policy?.secondFactorRoleIds ?? []
		},
		session: {
			idleHours: Math.ceil((settings.session?.idleLifetimeSecs ?? 0) / HOUR),
			absoluteHours: Math.ceil((settings.session?.absoluteLifetimeSecs ?? 0) / HOUR)
		},
		roles:
			roleList?.roles
				.filter(({ scope }) => scope === Scope.ORGANIZATION)
				.map(({ id, name }) => ({ id, name })) ?? null
	};
};

/** A form's whole number of hours of at least one, in seconds; `null` when it is not one. */
function hours(data: FormData, name: string): number | null {
	const value = Number(field(data, name));
	return Number.isInteger(value) && value >= 1 ? value * HOUR : null;
}

export const actions = {
	/** Replace the sign-in policy. */
	policy: async ({ locals, request }) => {
		const data = await request.formData();
		const strings = (name: string) => data.getAll(name).filter((value) => typeof value === 'string');
		const names = strings('methods');
		if (!names.every((name) => name in METHODS)) return fail(400, { error: 'invalid' } satisfies FormError);
		try {
			await locals.grpc.api(SignInSettingsServiceDefinition).updateSignInPolicy({
				policy: {
					permitRootSignIn: data.has('permit_root_sign_in'),
					methods: names.map((name) => METHODS[name as MethodName]),
					requireSecondFactor: data.has('require_second_factor'),
					secondFactorRoleIds: strings('second_factor_role_ids')
				}
			});
			return { done: 'policy' as const };
		} catch (e) {
			return refusedForm(e);
		}
	},
	/** Replace the session lifetimes, given in hours. */
	sessions: async ({ locals, request }) => {
		const data = await request.formData();
		const idleLifetimeSecs = hours(data, 'idle_hours');
		const absoluteLifetimeSecs = hours(data, 'absolute_hours');
		if (idleLifetimeSecs === null || absoluteLifetimeSecs === null) {
			return fail(400, { error: 'invalid' } satisfies FormError);
		}
		try {
			await locals.grpc
				.api(SignInSettingsServiceDefinition)
				.updateSessionLifetimes({ session: { idleLifetimeSecs, absoluteLifetimeSecs } });
			return { done: 'sessions' as const };
		} catch (e) {
			return refusedForm(e);
		}
	}
} satisfies Actions;
