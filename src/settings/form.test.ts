import { describe, expect, it } from 'vitest';
import { buildPatch, fieldForError, fromDraft, humanizeError, toDraft } from './form';
import type { FieldDef } from './catalog';

const f = (over: Partial<FieldDef>): FieldDef => ({
	key: 'activity_limit',
	label: 'Activity',
	help: '',
	kind: 'number',
	...over
});
const GB = 1073741824;

describe('toDraft', () => {
	it.each([
		['toggle true', f({ kind: 'toggle' }), true, true],
		['toggle null', f({ kind: 'toggle' }), null, false],
		['null text', f({ kind: 'text' }), null, ''],
		['list', f({ kind: 'list' }), ['en', 'fr'], 'en, fr'],
		['scaled number', f({ scale: GB }), 50 * GB, '50'],
		['plain number', f({}), 0.65, '0.65'],
		['numeric select', f({ kind: 'select' }), 720, '720']
	])('%s', (_n, field, raw, want) => {
		expect(toDraft(field, raw)).toEqual(want);
	});
});

describe('fromDraft', () => {
	it.each([
		['number', f({}), '12', 1, { ok: true, value: 12 }],
		['scaled', f({ scale: 86400 }), '7', 1, { ok: true, value: 604800 }],
		['not a number', f({}), 'abc', 1, { ok: false, error: 'Enter a number.' }],
		['empty number', f({}), '', 1, { ok: false, error: 'Enter a number.' }],
		['empty with clearAs', f({ clear_as: -1 }), '', 1, { ok: true, value: -1 }],
		[
			'below min',
			f({ min: 10, max: 20, unit: 'seconds' }),
			'5',
			1,
			{ ok: false, error: 'Use a value from 10 to 20 seconds.' }
		],
		['above max', f({ max: 1 }), '2', 1, { ok: false, error: 'Use 1 or less.' }],
		['a part of a whole', f({ step: 1 }), '2.5', 1, { ok: false, error: 'Use a whole number.' }],
		['list', f({ kind: 'list' }), ' en, ,fr ', [], { ok: true, value: ['en', 'fr'] }],
		['empty list', f({ kind: 'list' }), '', [], { ok: true, value: [] }],
		['empty text clears', f({ kind: 'text' }), '  ', 'x', { ok: true, value: '' }],
		['numeric select', f({ kind: 'select' }), '6', 3, { ok: true, value: 6 }],
		['string select', f({ kind: 'select' }), 'auto', 'off', { ok: true, value: 'auto' }]
	])('%s', (_n, field, draft, raw, want) => {
		expect(fromDraft(field, draft, raw)).toEqual(want);
	});
});

describe('buildPatch', () => {
	const fields: FieldDef[] = [
		{ key: 'watcher_enabled', label: 'Watch', help: '', kind: 'toggle' },
		{ key: 'activity_limit', label: 'Activity', help: '', kind: 'number', min: 10 },
		{ key: 'public_url', label: 'Public', help: '', kind: 'text' }
	];
	const config = { watcher_enabled: false, activity_limit: 100, public_url: null };
	it.each([
		['nothing edited', {}, {}, {}],
		['edited back to the same value', { activity_limit: '100', public_url: '' }, {}, {}],
		[
			'changed values only',
			{ watcher_enabled: true, activity_limit: '100' },
			{ watcher_enabled: true },
			{}
		],
		['invalid value', { activity_limit: '3' }, {}, { activity_limit: 'Use 10 or more.' }],
		['cleared text', { public_url: 'x' }, { public_url: 'x' }, {}]
	])('%s', (_n, edits, patch, errors) => {
		expect(buildPatch(fields, config, edits)).toEqual({ patch, errors });
	});
});

describe('API errors', () => {
	const fields: FieldDef[] = [
		{ key: 'activity_limit', label: 'Activity items shown', help: '', kind: 'number' },
		{ key: 'activity', label: 'Activity', help: '', kind: 'number' },
		{ key: 'public_url', label: 'Public URL', help: '', kind: 'text' }
	];
	it.each([
		['activity_limit must be > 0', 'activity_limit', 'Activity items shown must be > 0'],
		['activity must be > 0', 'activity', 'Activity must be > 0'],
		['public URL must start with http', undefined, 'Public URL must start with http']
	])('%s', (msg, key, human) => {
		expect(fieldForError(msg, fields)?.key).toBe(key);
		expect(humanizeError(msg, fields)).toBe(human);
	});
});
