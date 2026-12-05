import { untrack } from 'svelte';
import { toast } from 'svelte-sonner';
import { formErrorMessage, type FormError } from '#lib/form-error.js';

/**
 * Pop a toast for each result of the page's form actions. `form` reads the
 * page's `form`; a failure (a {@link FormError}) toasts its message, and any
 * other result `success(result)`, unless that is `null`. Call it while the
 * page initialises. Each submission is a new `form`, so the same result twice
 * toasts twice; a result the page opened with (a submission without
 * JavaScript) toasts once it hydrates.
 */
export function toastResults<T extends object>(
	form: () => T | null | undefined,
	success: (result: Exclude<T, { error: unknown }>) => string | null
) {
	$effect(() => {
		const result = form();
		if (!result) return;
		untrack(() => {
			if ('error' in result) {
				toast.error(formErrorMessage(result as FormError));
				return;
			}
			const message = success(result as Exclude<T, { error: unknown }>);
			if (message !== null) toast.success(message);
		});
	});
}
