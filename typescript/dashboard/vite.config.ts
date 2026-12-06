import { paraglideVitePlugin } from '@inlang/paraglide-js';
import { svelteDevtools } from '@sveltejs/vite-devtools-svelte';
import { enhancedImages } from '@sveltejs/enhanced-img';
import tailwindcss from '@tailwindcss/vite';
import adapter from '@sveltejs/adapter-bun';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

export default defineConfig({
	plugins: [
		svelteDevtools(),
		enhancedImages(),
		tailwindcss(),
		sveltekit({
			compilerOptions: {
				// Force runes mode for the project, except for libraries. Can be removed in svelte 6.
				runes: ({ filename }) => filename.split(/[/\\]/).includes('node_modules') ? undefined : true,
				experimental: { async: true }
			},
			adapter: adapter(),
			// SvelteKit adds a per-response nonce for its own bootstrap script, so
			// no inline script runs without one. In dev it also allows inline
			// <style>, which Vite injects.
			csp: {
				mode: 'auto',
				directives: {
					'default-src': ['self'],
					'script-src': ['self'],
					'style-src': ['self'],
					// Style attributes: app.html's wrapper and shadcn-svelte components
					// render them. They cannot run script.
					'style-src-attr': ['unsafe-inline'],
					// Application icons are administrator-given `https` URLs on other
					// origins.
					'img-src': ['self', 'https:'],
					'object-src': ['none'],
					'base-uri': ['self'],
					'frame-ancestors': ['none']
					// No `form-action`: browsers apply it to the redirect after a
					// submission, and the consent page (#45) redirects to the relying
					// party's origin.
				}
			},
			experimental: { remoteFunctions: true }
		}),

		paraglideVitePlugin({
			project: './project.inlang',
			outdir: './src/lib/paraglide',
			emitTsDeclarations: true
		})
	],
	// `web_origin` defaults to http://localhost:5173, and hooks.server.ts
	// serves pages on that origin only: never move to another port.
	server: { port: 5173, strictPort: true },
	devtools: { apply: 'serve', clientAuth: true }
});
