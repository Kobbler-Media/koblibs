export const GENERIC_ERROR = 'Something went wrong. Try again.';

/** A 4xx message is the server explaining what was wrong with the request; anything else is an internal detail the user cannot act on. */
export function errorText(e: unknown, fallback = GENERIC_ERROR): string {
	const status = typeof e === 'object' && e !== null && 'status' in e ? Number(e.status) : NaN;
	if (status >= 400 && status < 500 && e instanceof Error && e.message) return e.message;
	return fallback;
}
