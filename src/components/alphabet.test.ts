import { describe, expect, it } from 'vitest';
import { render } from 'svelte/server';
import AlphaBar from './AlphaBar.svelte';
import { ALPHABET, letterKeys } from '../utils/alphabet';

const enabled = (have: string[]) =>
	letterKeys(have)
		.filter((k) => k.enabled)
		.map((k) => k.letter);

describe('letterKeys', () => {
	it.each<[string, string[], string[]]>([
		['unknown letters leave every key on', [], ALPHABET],
		['only the letters that exist', ['B', 'Z'], ['B', 'Z']],
		['lower case counts', ['b'], ['B']],
		['digits and symbols land on #', ['7', '!'], ['#']],
		['# itself', ['#', 'A'], ['#', 'A']]
	])('%s', (_, have, want) => expect(enabled(have)).toEqual(want));

	it('names # for screen readers', () => {
		expect(letterKeys([])[0]).toEqual({ letter: '#', label: 'Numbers and symbols', enabled: true });
	});
});

describe('AlphaBar', () => {
	const html = (props: { letters: string[]; busy?: boolean }) =>
		render(AlphaBar, { props: { ...props, onjump: () => {} } }).body;
	const disabled = (h: string) => (h.match(/<button[^>]*disabled/g) ?? []).length;

	it('renders Top then # and A to Z', () => {
		const labels = [...html({ letters: [] }).matchAll(/<button[^>]*>([^<]*)<\/button>/g)].map(
			(m) => m[1]
		);
		expect(labels).toEqual(['Top', ...ALPHABET]);
	});

	it.each<[string, { letters: string[]; busy?: boolean }, number]>([
		['nothing disabled when letters are unknown', { letters: [] }, 0],
		['letters with no titles are disabled', { letters: ['A', 'B'] }, 25],
		['every letter is disabled while a jump runs', { letters: [], busy: true }, 28]
	])('%s', (_, props, n) => expect(disabled(html(props))).toBe(n));
});
