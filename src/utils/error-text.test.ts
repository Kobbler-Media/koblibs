import { describe, expect, it } from 'vitest';
import { errorText, GENERIC_ERROR } from './error-text';
import { toasts } from '../stores/toasts.svelte';

const failed = (status: number, message: string) => Object.assign(new Error(message), { status });

describe('errorText', () => {
	it.each<[string, unknown, string]>([
		['a 400 explains the request', failed(400, 'Name is taken.'), 'Name is taken.'],
		['a 409 explains the conflict', failed(409, 'already queued'), 'already queued'],
		['a 500 hides the server detail', failed(500, 'database error'), 'Could not save.'],
		['a 503 hides the server detail', failed(503, 'upstream timed out'), 'Could not save.'],
		['a 4xx with no message falls back', failed(404, ''), 'Could not save.'],
		['a network failure falls back', new TypeError('Failed to fetch'), 'Could not save.'],
		['an error with no status falls back', new Error('pool timed out'), 'Could not save.'],
		['a thrown string falls back', 'boom', 'Could not save.']
	])('%s', (_, e, want) => expect(errorText(e, 'Could not save.')).toBe(want));

	it('uses a plain sentence when the caller gives none', () => {
		expect(errorText(failed(502, 'bad gateway'))).toBe(GENERIC_ERROR);
		expect(GENERIC_ERROR).toMatch(/^[A-Z].*\.$/);
	});
});

describe('toasts.error', () => {
	it.each<[string, unknown, string]>([
		['adds a 4xx explanation', failed(409, 'already queued'), 'Scan failed: already queued'],
		['leaves out a 5xx detail', failed(500, 'database error'), 'Scan failed'],
		['leaves out a network failure', new TypeError('Failed to fetch'), 'Scan failed']
	])('%s', (_, e, want) => {
		toasts.error('Scan failed', e);
		expect(toasts.items.at(-1)?.message).toBe(want);
	});
});
