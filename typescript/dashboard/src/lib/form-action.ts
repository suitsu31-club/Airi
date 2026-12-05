import { page } from '$app/state';

/**
 * The URL of this page's form action `name`, keeping the page's query. A
 * submission lands on its action's URL less the action, so without the
 * query the page would lose what it shows (`?group=…`, `?page=…`).
 */
export function formAction(name: string): string {
	const query = page.url.searchParams.toString();
	return query === '' ? `?/${name}` : `?${query}&/${name}`;
}
