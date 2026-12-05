// See https://svelte.dev/docs/kit/types#app.d.ts
// for information about these interfaces
import type { GetSiteMetadataResponse } from 'app-protobuf/base/edge/site';
import type { Member } from 'app-protobuf/membership/api/member';
import type { Clients } from 'grpc-client';

declare global {
	namespace App {
		// interface Error {}
		interface Locals {
			/** The site's metadata; the request is on its `webOrigin`. */
			site: GetSiteMetadataResponse;
			/** The signed-in member; `null` when signed out. */
			member: Member | null;
			/** Clients that call app-server for this request's end user. */
			grpc: Clients;
		}
		/** The root layout's data, which every page has. */
		interface PageData {
			site: { name: string; description: string };
		}
		// interface PageState {}
		// interface Platform {}
	}
}

export {};
