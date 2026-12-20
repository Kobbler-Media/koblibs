import { describe, expect, it } from 'vitest';
import { render } from 'svelte/server';
import AlphaBar from './AlphaBar.svelte';
import { ALPHABET, letterAt, letterKeys, letterMarks, letterOf } from '../utils/alphabet';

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

describe('letterOf', () => {
	it.each<[string, string | null, string]>([
		['Dune', null, 'D'],
		['The Odyssey', null, 'O'],
		['An Education', null, 'E'],
		['A Quiet Place', null, 'Q'],
		['Anna', null, 'A'],
		['The', null, 'T'],
		['12 Monkeys', null, '#'],
		['Éclair', null, '#'],
		['The Odyssey', 'odyssey', 'O'],
		['', null, '#']
	])('%s (%s)', (title, sort, want) => expect(letterOf(title, sort)).toBe(want));
});

describe('letterMarks', () => {
	const draw = (h: number) =>
		letterMarks(27, h)
			.map((m) => ({ letter: 'x', dot: '.', none: ' ' })[m])
			.join('');
	it.each([
		['tall enough for all', 600, 'x'.repeat(27)],
		['every second letter', 300, 'x.'.repeat(13) + 'x'],
		['every third', 130, 'x. '.repeat(9)]
	])('%s', (_, h, want) => expect(draw(h)).toBe(want));
});

describe('letterAt', () => {
	const all = letterKeys([]);
	it.each([
		['the top', 0, all, '#'],
		['past the top', -40, all, '#'],
		['the middle', 135, all, 'M'],
		['past the end', 900, all, 'Z'],
		['the nearest letter with titles', 135, letterKeys(['A', 'K', 'Z']), 'K']
	] as const)('%s', (_, y, keys, want) => expect(letterAt(y, 270, keys)).toBe(want));
});

describe('AlphaBar', () => {
	const html = (props: { letters: string[]; current?: string }) =>
		render(AlphaBar, { props: { ...props, onjump: () => {} } }).body;

	it('has a key for # and A to Z', () =>
		expect([...html({ letters: [] }).matchAll(/aria-label="([^"]*)"/g)].map((m) => m[1])).toEqual([
			'Jump to letter',
			'Numbers and symbols',
			...ALPHABET.slice(1)
		]));
	it('turns off letters with no titles', () =>
		expect((html({ letters: ['A', 'B'] }).match(/<button[^>]*disabled/g) ?? []).length).toBe(25));
	it('marks the letter on screen', () =>
		expect(html({ letters: [], current: 'K' })).toMatch(
			/aria-current="true"[^>]*aria-label="K"|aria-label="K"[^>]*aria-current="true"/
		));
});
