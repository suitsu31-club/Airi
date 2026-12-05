// See https://svelte.dev/docs/kit/types#app.d.ts
// for information about these interfaces
import type { Member } from 'app-protobuf/membership/api/member';
import type { Clients } from 'grpc-client';

declare global {
	namespace App {
		// interface Error {}
		interface Locals {
			/** The signed-in member; `null` when signed out. */
			member: Member | null;
			/** Clients that call app-server for this request's end user. */
			grpc: Clients;
		}
		// interface PageData {}
		// interface PageState {}
		// interface Platform {}
	}
}

export {};
