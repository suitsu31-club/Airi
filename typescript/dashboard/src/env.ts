import { defineEnvVars } from '@sveltejs/kit/env';

export const variables = defineEnvVars({
	GRPC_API_URL: {
		description: "app-server's `api` gRPC listener (`GRPC_API_LISTEN` there).",
		schema: (value) => value || 'http://127.0.0.1:50051'
	},
	GRPC_EDGE_URL: {
		description: "app-server's `edge` gRPC listener (`GRPC_EDGE_LISTEN` there).",
		schema: (value) => value || 'http://127.0.0.1:50052'
	},
	EDGE_SECRET: {
		description:
			"The secret app-server's `edge` listener checks: the same value as its `EDGE_SECRET`. Required to serve; `init` in hooks.server.ts refuses to start without it.",
		// Optional here: the build runs this validation too, and a secret has no
		// business being in the build environment.
		schema: (value) => value || undefined
	}
});
