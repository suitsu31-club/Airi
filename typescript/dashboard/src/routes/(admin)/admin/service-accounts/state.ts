import { ServiceAccountState } from 'app-protobuf/membership/api/service_account';

/** A service account's state, by the name the service account pages use. */
export type ServiceAccountStateName = 'active' | 'suspended' | 'deleted';

const STATES: Partial<Record<ServiceAccountState, ServiceAccountStateName>> = {
	[ServiceAccountState.ACTIVE]: 'active',
	[ServiceAccountState.SUSPENDED]: 'suspended',
	[ServiceAccountState.DELETED]: 'deleted'
};

export function accountStateName(state: ServiceAccountState): ServiceAccountStateName | null {
	return STATES[state] ?? null;
}

/** The state a page's `state` parameter names. */
export function accountStateOf(name: string | null): ServiceAccountState | undefined {
	const entry = Object.entries(STATES).find(([, value]) => value === name);
	return entry === undefined ? undefined : (Number(entry[0]) as ServiceAccountState);
}
