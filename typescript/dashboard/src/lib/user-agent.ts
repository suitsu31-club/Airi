import { m } from '#lib/paraglide/messages.js';

/** Browsers by their user-agent token, tested in order: Edge and Chrome also claim to be Safari. */
const BROWSERS: [RegExp, string][] = [
	[/Edg\//, 'Edge'],
	[/Firefox\//, 'Firefox'],
	[/Chrome\//, 'Chrome'],
	[/Safari\//, 'Safari']
];

/** Operating systems, tested in order: Android also says Linux, iOS also says Mac OS X. */
const SYSTEMS: [RegExp, string][] = [
	[/Windows/, 'Windows'],
	[/Android/, 'Android'],
	[/iPhone|iPad/, 'iOS'],
	[/Mac OS X/, 'macOS'],
	[/Linux/, 'Linux']
];

/** The device a `User-Agent` names, as "<browser> on <OS>". */
export function deviceOf(userAgent: string | undefined): string {
	if (userAgent === undefined) return m.device_unknown();
	const [browser, os] = [BROWSERS, SYSTEMS].map(
		(table) => table.find(([pattern]) => pattern.test(userAgent))?.[1] ?? m.device_unknown()
	);
	return m.device_browser_on_os({ browser, os });
}
