import { describe, expect, it } from 'vitest';
import { createRawSnippet } from 'svelte';
import { render } from 'svelte/server';
import { clampScore, scoreTone } from '../utils/score';
import { toneColor } from './tone';
import ScoreBar from './ScoreBar.svelte';
import CheckList from './CheckList.svelte';
import StoryTimeline from './StoryTimeline.svelte';
import StoryStep from './StoryStep.svelte';
import IconTile from './IconTile.svelte';
import StatTile from './StatTile.svelte';
import ProviderGrid from './ProviderGrid.svelte';
import Segmented from './Segmented.svelte';
import StatusPill from './StatusPill.svelte';
import EditorSheet from './EditorSheet.svelte';
import AdvancedBlock from '../settings/AdvancedBlock.svelte';
import { advanced } from '../settings/advanced.svelte';

const clean = (h: string) => h.replace(/<!--[^>]*-->/g, '');
const snip = (html: string) => createRawSnippet(() => ({ render: () => html }));
const icon = snip('<svg class="ic"></svg>');

describe('scores', () => {
	it.each<[number, number]>([
		[92.4, 92],
		[-3, 0],
		[140, 100],
		[NaN, 0]
	])('clampScore(%s) = %s', (v, want) => expect(clampScore(v)).toBe(want));
	it.each<[number, string]>([
		[92, 'ok'],
		[80, 'ok'],
		[74, 'warn'],
		[50, 'warn'],
		[49, 'bad']
	])('scoreTone(%s) = %s', (v, want) => expect(scoreTone(v)).toBe(want));
});

describe('ScoreBar', () => {
	it('fills to the score in its tone and says it out of 100', () => {
		const h = render(ScoreBar, { props: { value: 74 } }).body;
		expect(h).toContain('width: 74%');
		expect(h).toContain('background: var(--warn)');
		expect(h).toContain('aria-valuetext="74 out of 100"');
		expect(h).toMatch(/>74<\/b>/);
	});
	it('takes a tone over the automatic one', () =>
		expect(render(ScoreBar, { props: { value: 20, tone: 'ok' } }).body).toContain('var(--ok)'));
});

describe('toneColor', () => {
	it('maps every tone to a token', () => {
		for (const t of ['ok', 'warn', 'want', 'busy', 'bad', 'quiet'] as const)
			expect(toneColor(t)).toMatch(/^var\(--/);
	});
	it('StatusPill has a warn style', () =>
		expect(render(StatusPill, { props: { label: 'Not sure', tone: 'warn' } }).body).toContain(
			'pill warn'
		));
});

describe('CheckList', () => {
	it('renders each tick in its state with the state spoken', () => {
		const h = render(CheckList, {
			props: {
				items: [
					{ state: 'ok', title: 'Signed in', body: 'Checked a moment ago' },
					{ state: 'err', title: 'Downloads fail' },
					{ state: 'pending', title: 'Checking speed' }
				]
			}
		}).body;
		expect(h.match(/<li class="(\w+)/g)?.map((m) => m.slice(11))).toEqual(['ok', 'err', 'pending']);
		expect(h).toContain('Passed: </span>Signed in');
		expect(h).toContain('Failed: </span>Downloads fail');
		expect(h).toContain('Checked a moment ago');
	});
});

describe('StoryTimeline', () => {
	it('renders steps with time, tone, icon, title and body', () => {
		const children = createRawSnippet(() => ({ render: () => '<li>x</li>' }));
		expect(render(StoryTimeline, { props: { label: 'What happened', children } }).body).toMatch(
			/<ol[^>]*aria-label="What happened"/
		);

		const h = clean(
			render(StoryStep, {
				props: {
					title: 'Kobbler asked for it',
					time: '20:22',
					tone: 'bad',
					icon,
					children: snip('<p>Body</p>')
				}
			}).body
		);
		expect(h).toContain('--step-color: var(--err)');
		expect(h).toContain('class="ic"');
		expect(h).toMatch(/20:22 <\/span>Kobbler asked for it/);
		expect(h).toContain('<p>Body</p>');
	});
	it('draws a dot without an icon and no time without one', () => {
		const h = render(StoryStep, { props: { title: 'Tidied up' } }).body;
		expect(h).toContain('class="dot');
		expect(h).not.toContain('t-inline');
	});
});

describe('IconTile', () => {
	it.each<[Record<string, unknown>, string]>([
		[{ accent: 'movies' }, 'var(--acc-movies)'],
		[{ tone: 'busy' }, 'var(--acc-down)'],
		[{ accent: 'tv', tone: 'bad' }, 'var(--acc-tv)'],
		[{}, 'var(--text-lo)']
	])('%o is tinted %s', (props, want) =>
		expect(render(IconTile, { props: { ...props, children: icon } }).body).toContain(
			`--tile-color: ${want}`
		)
	);
	it('is decorative unless labelled', () => {
		expect(render(IconTile, { props: { children: icon } }).body).toContain('aria-hidden="true"');
		expect(
			render(IconTile, { props: { children: icon, label: 'Movie', size: 'lg' } }).body
		).toMatch(/class="tile lg[^"]*"[^>]*role="img" aria-label="Movie"/);
	});
});

describe('StatTile', () => {
	it('shows value, unit and label, in a card unless plain', () => {
		const h = clean(
			render(StatTile, { props: { value: '78', unit: 'MB/s', label: 'on average' } }).body
		);
		expect(h).toMatch(/78<span[^>]*> MB\/s<\/span>/);
		expect(h).toContain('on average');
		expect(h).toMatch(/class="stat[^"]*\bcard\b/);
		expect(render(StatTile, { props: { value: '1', label: 'x', plain: true } }).body).not.toMatch(
			/class="stat[^"]*\bcard\b/
		);
	});
});

describe('ProviderGrid', () => {
	const items = [
		{ id: 'ninja', name: 'Newsgroup Ninja', sub: 'Omicron network' },
		{ id: 'eweka', name: 'Eweka' }
	];
	const radios = (h: string) =>
		[...h.matchAll(/<button[^>]*role="radio"[^>]*aria-checked="(\w+)"[^>]*tabindex="(-?\d)"/g)].map(
			(m) => [m[1], m[2]]
		);

	it('is a radio group ending in Something else', () => {
		const h = render(ProviderGrid, { props: { items, label: 'Provider' } }).body;
		expect(h).toMatch(/role="radiogroup"[^>]*aria-label="Provider"/);
		expect(h).toContain('Something else');
		expect(radios(h)).toHaveLength(3);
	});
	it('with nothing picked only the first tile takes focus', () => {
		expect(radios(render(ProviderGrid, { props: { items, label: 'P' } }).body)).toEqual([
			['false', '0'],
			['false', '-1'],
			['false', '-1']
		]);
	});
	it('the picked tile is checked and takes focus', () => {
		expect(
			radios(render(ProviderGrid, { props: { items, label: 'P', value: 'other' } }).body)
		).toEqual([
			['false', '-1'],
			['false', '-1'],
			['true', '0']
		]);
	});
	it('can leave out Something else', () => {
		const h = render(ProviderGrid, { props: { items, label: 'P', other: null } }).body;
		expect(h).not.toContain('Something else');
	});
});

describe('Segmented', () => {
	it('is a radio group on the seg-bar with the value checked', () => {
		const h = render(Segmented, {
			props: {
				options: [
					{ value: '720', label: '720p' },
					{ value: '1080', label: '1080p' }
				],
				value: '1080',
				label: 'Picture'
			}
		}).body;
		expect(h).toMatch(/class="seg-bar[^"]*" role="radiogroup" aria-label="Picture"/);
		expect(h).toMatch(/aria-checked="false" tabindex="-1"[^>]*>720p/);
		expect(h).toMatch(/aria-checked="true" tabindex="0"[^>]*>1080p/);
	});
});

describe('AdvancedBlock', () => {
	const html = (force = false) =>
		render(AdvancedBlock, { props: { force, children: snip('<p>expert</p>') } }).body;
	it('is hidden while the Advanced switch is off', () => {
		advanced.on = false;
		expect(html()).not.toContain('expert');
	});
	it('shows when the switch is on', () => {
		advanced.on = true;
		expect(html()).toContain('expert');
		advanced.on = false;
	});
	it('shows when forced', () => {
		const h = html(true);
		expect(h).toContain('expert');
		expect(h).toContain('Advanced</h3>');
	});
});

describe('EditorSheet', () => {
	it('passes subtitle, header aside, footer start and the bottom-sheet layout through', () => {
		const h = render(EditorSheet, {
			props: {
				title: 'NZBgeek',
				subtitle: 'Usenet index',
				bottomSheet: true,
				onSubmit: async () => {},
				onClose: () => {},
				children: snip('<label>Name</label>'),
				headerAside: snip('<span>switch</span>'),
				footerStart: snip('<button>Remove</button>')
			}
		}).body;
		expect(h).toMatch(/class="modal[^"]*\bsheet\b[^"]*\bbottom\b/);
		expect(h).toContain('Usenet index');
		expect(h).toContain('<span>switch</span>');
		expect(h).toMatch(/class="start[^"]*"><button>Remove<\/button>/);
	});
	it('stays full-screen on phones by default', () => {
		const h = render(EditorSheet, {
			props: { title: 'x', onSubmit: async () => {}, onClose: () => {}, children: snip('<p></p>') }
		}).body;
		expect(h).not.toMatch(/class="modal[^"]*\bbottom\b/);
	});
});
