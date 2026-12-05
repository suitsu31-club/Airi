/**
 * Passkey ceremonies in the browser. app-server answers WebAuthn options as
 * `{"publicKey": {...}}` JSON (`proto/auth/edge/passkey.proto`), and takes
 * the credential as `PublicKeyCredential.toJSON()` writes it.
 */
import { deserialize, type ActionResult } from '$app/forms';

/**
 * Post `fields` to the page's form action `action`, as `use:enhance` does,
 * keeping the page's query (`return_to`).
 */
export async function postAction(action: string, fields: Record<string, string>): Promise<ActionResult> {
	const body = new FormData();
	for (const [name, value] of Object.entries(fields)) body.set(name, value);
	const url = new URL(location.href);
	// A form posted without JavaScript leaves its `?/action` in the address.
	for (const name of [...url.searchParams.keys()]) if (name.startsWith('/')) url.searchParams.delete(name);
	url.searchParams.set(`/${action}`, '');
	const response = await fetch(url, {
		method: 'POST',
		body,
		headers: { accept: 'application/json', 'x-sveltekit-action': 'true' }
	});
	return deserialize(await response.text());
}

/** Whether `e` is the visitor (or the browser) turning the ceremony down. */
function declined(e: unknown): boolean {
	return e instanceof DOMException && (e.name === 'AbortError' || e.name === 'NotAllowedError');
}

/**
 * Ask the browser for a passkey with the request options `optionsJson`;
 * the credential as JSON, or `null` when it was turned down or aborted.
 */
export async function getCredential(
	optionsJson: string,
	mediation: CredentialMediationRequirement | undefined,
	signal: AbortSignal
): Promise<string | null> {
	const publicKey = PublicKeyCredential.parseRequestOptionsFromJSON(JSON.parse(optionsJson).publicKey);
	try {
		const credential = await navigator.credentials.get({ publicKey, mediation, signal });
		return credential instanceof PublicKeyCredential ? JSON.stringify(credential.toJSON()) : null;
	} catch (e) {
		if (declined(e)) return null;
		throw e;
	}
}

/** Create a passkey with the creation options `optionsJson`, as {@link getCredential}. */
export async function createCredential(optionsJson: string): Promise<string | null> {
	const publicKey = PublicKeyCredential.parseCreationOptionsFromJSON(JSON.parse(optionsJson).publicKey);
	try {
		const credential = await navigator.credentials.create({ publicKey });
		return credential instanceof PublicKeyCredential ? JSON.stringify(credential.toJSON()) : null;
	} catch (e) {
		if (declined(e)) return null;
		throw e;
	}
}
