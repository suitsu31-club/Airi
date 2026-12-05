<script lang="ts">
	import { applyAction } from '$app/forms';
	import { IconFingerprint } from '@tabler/icons-svelte';
	import { onMount } from 'svelte';
	import { Button } from '#lib/components/ui/button/index.js';
	import type { FormError } from '#lib/form-error.js';
	import { m } from '#lib/paraglide/messages.js';
	import { createCredential, getCredential, postAction } from '#lib/passkey.js';

	/**
	 * A passkey ceremony on the page's form actions `passkeyOptions` (answers
	 * `{ options }`) and `passkey` (takes `credential`): signing in with one,
	 * or enrolling a new one. With `autofill`, the page's passkeys are also
	 * offered in the browser's autofill of the `username webauthn` field.
	 */
	let {
		mode,
		autofill = false,
		label,
		onerror
	}: {
		mode: 'sign-in' | 'enrol';
		autofill?: boolean;
		label: string;
		/** A failure of the ceremony itself, or `null` when a new one starts. */
		onerror: (e: FormError | null) => void;
	} = $props();

	let hydrated = $state(false);
	let busy = $state(false);
	/** The autofill request waiting in the background, if any. */
	let conditional: AbortController | null = null;

	/** Run one ceremony, and apply where the page's action sends the visitor. */
	async function ceremony(mediation: CredentialMediationRequirement | undefined, signal: AbortSignal) {
		const options = await postAction('passkeyOptions', {});
		if (options.type !== 'success' || typeof options.data?.options !== 'string') {
			await applyAction(options);
			return;
		}
		const credential =
			mode === 'enrol'
				? await createCredential(options.data.options)
				: await getCredential(options.data.options, mediation, signal);
		if (credential === null) return;
		const result = await postAction('passkey', { credential });
		await applyAction(result);
	}

	async function start() {
		conditional?.abort();
		conditional = null;
		busy = true;
		onerror(null);
		try {
			await ceremony(undefined, new AbortController().signal);
		} catch {
			onerror({ error: 'passkey_failed' });
		} finally {
			busy = false;
		}
	}

	onMount(() => {
		hydrated = true;
		if (!autofill || mode !== 'sign-in') return;
		const controller = new AbortController();
		conditional = controller;
		PublicKeyCredential.isConditionalMediationAvailable?.()
			.then((available) => (available ? ceremony('conditional', controller.signal) : undefined))
			.catch(() => {
				// The autofill is a convenience: the button still works.
			});
		return () => controller.abort();
	});
</script>

<Button variant="outline" class="w-full" disabled={!hydrated || busy} onclick={start}>
	<IconFingerprint data-icon="inline-start" />
	{label}
</Button>
<noscript><p class="text-sm text-muted-foreground">{m.passkey_needs_javascript()}</p></noscript>
