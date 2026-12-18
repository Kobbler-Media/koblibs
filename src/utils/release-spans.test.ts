import { describe, expect, it } from 'vitest';
import { render } from 'svelte/server';
import { splitRelease, type ReleaseSpan } from './release-spans';
import ReleaseName from '../components/ReleaseName.svelte';

const marked = (spans: ReleaseSpan[]) =>
	spans.filter((s) => s.state !== 'plain').map((s) => `${s.state}:${s.text}`);

describe('splitRelease', () => {
	const name = 'MotoGP.2026.Round22.Spain.Valencia.Race.MOTOGPTV.WEB-DL.1080p.H264.English-MWR';

	it('marks matched and unplaced words and keeps the rest plain', () => {
		const spans = splitRelease(name, ['MotoGP', '2026', 'Valencia', 'Race'], ['Round22', 'Spain']);
		expect(marked(spans)).toEqual([
			'matched:MotoGP',
			'matched:2026',
			'unplaced:Round22',
			'unplaced:Spain',
			'matched:Valencia',
			'matched:Race'
		]);
		expect(spans.map((s) => s.text).join('')).toBe(name);
	});

	it.each<[string, string, string[], string[], string[]]>([
		['case-insensitive', 'the.office.S01', ['The Office'], [], ['matched:the.office']],
		[
			'multi-word terms cross any separator',
			'Spider_Man-No.Way Home',
			['spider man no way home'],
			[],
			['matched:Spider_Man-No.Way Home']
		],
		['whole words only', 'Racer.Race', ['Race'], [], ['matched:Race']],
		[
			'longer term wins over its own words',
			'Dune.Part.Two',
			['Dune', 'Dune Part Two'],
			[],
			['matched:Dune.Part.Two']
		],
		['matched beats unplaced for the same word', 'Dune.2021', ['Dune'], ['Dune'], ['matched:Dune']],
		['regex characters are literal', 'Who.US.2024', ['(US)'], [], []],
		['unicode words', 'Amélie.2001', ['Amélie'], [], ['matched:Amélie']]
	])('%s', (_, n, m, u, want) => expect(marked(splitRelease(n, m, u))).toEqual(want));

	it('no terms is one plain span', () =>
		expect(splitRelease('A.B', [], [])).toEqual([{ text: 'A.B', state: 'plain' }]));
	it('blank terms are ignored', () =>
		expect(splitRelease('A.B', ['', '  '])).toEqual([{ text: 'A.B', state: 'plain' }]));
	it('no name is no spans', () => expect(splitRelease('', ['A'])).toEqual([]));
});

describe('ReleaseName', () => {
	it('splits a name and shows a legend for what it marked', () => {
		const h = render(ReleaseName, {
			props: { name: 'Clayface.2026.Extra', matched: ['Clayface'], unplaced: ['Extra'] }
		}).body.replace(/<!--[^>]*-->/g, '');
		expect(h).toMatch(
			/<mark class="matched[^"]*">Clayface<\/mark>.2026.<mark class="unplaced[^"]*">Extra<\/mark>/
		);
		expect(h).toContain('matched');
		expect(h).toContain("we couldn't place these words");
	});
	it('takes ready-made spans and leaves out legend entries it has nothing for', () => {
		const h = render(ReleaseName, {
			props: {
				spans: [
					{ text: 'Dune', state: 'matched' },
					{ text: '.2021', state: 'plain' }
				]
			}
		}).body;
		expect(h).toContain('>Dune</mark>');
		expect(h).not.toContain('place these words');
	});
	it('no legend when asked', () => {
		const h = render(ReleaseName, {
			props: { name: 'Dune', matched: ['Dune'], legend: false }
		}).body;
		expect(h).not.toContain('class="legend');
	});
});
