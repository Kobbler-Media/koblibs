import { describe, expect, it } from 'vitest';
import { render } from 'svelte/server';
import { areaPath, barFractions, chartPoints, linePath, peak } from './chart';
import AreaChart from '../components/AreaChart.svelte';
import Sparkline from '../components/Sparkline.svelte';
import BarChart from '../components/BarChart.svelte';

describe('peak', () => {
	it.each<[string, number[], number | undefined, number]>([
		['largest value', [3, 9, 4], undefined, 9],
		['given max wins', [3, 9], 20, 20],
		['all zero is 1, so nothing divides by 0', [0, 0], undefined, 1],
		['empty is 1', [], undefined, 1],
		['ignores NaN, Infinity and negatives', [NaN, Infinity, -5, 2], undefined, 2]
	])('%s', (_, values, max, want) => expect(peak(values, max)).toBe(want));
});

describe('chartPoints', () => {
	it('spreads values across the width with 0 at the bottom and the peak at the top', () => {
		expect(chartPoints([0, 5, 10], 100, 50, { pad: 0 })).toEqual([
			[0, 50],
			[50, 25],
			[100, 0]
		]);
	});
	it('keeps a pad off both edges', () => {
		expect(chartPoints([0, 10], 100, 50, { pad: 1 })).toEqual([
			[0, 49],
			[100, 1]
		]);
	});
	it('clamps values above max', () =>
		expect(chartPoints([20, 5], 10, 10, { max: 10, pad: 0 })[0]).toEqual([0, 0]));
	it('draws one value as a flat line across', () =>
		expect(chartPoints([4], 100, 20, { pad: 0 })).toEqual([
			[0, 0],
			[100, 0]
		]));
	it('has no points for no values', () => expect(chartPoints([], 100, 20)).toEqual([]));
	it('treats bad values as 0', () =>
		expect(chartPoints([NaN, 10], 10, 10, { pad: 0 })[0]).toEqual([0, 10]));
});

describe('paths', () => {
	const pts = chartPoints([0, 10, 5], 100, 40, { pad: 0 });
	it('line moves then draws, one decimal', () => expect(linePath(pts)).toBe('M0 40 L50 0 L100 20'));
	it('area closes down to the baseline', () =>
		expect(areaPath(pts, 40)).toBe('M0 40 L50 0 L100 20 L100 40 L0 40 Z'));
	it('nothing for no points', () => {
		expect(linePath([])).toBe('');
		expect(areaPath([], 40)).toBe('');
	});
	it('rounds to one decimal', () => expect(linePath([[1 / 3, 2 / 3]])).toBe('M0.3 0.7'));
});

describe('barFractions', () => {
	it.each<[string, number[], number | undefined, number[]]>([
		['share of the largest', [5, 10, 0], undefined, [0.5, 1, 0]],
		['share of a fixed max', [5, 10], 20, [0.25, 0.5]],
		['all zero stays zero', [0, 0], undefined, [0, 0]]
	])('%s', (_, values, max, want) => expect(barFractions(values, max)).toEqual(want));
});

describe('AreaChart', () => {
	const html = (props: Record<string, unknown>) =>
		render(AreaChart, { props: { values: [1, 2, 3], ...props } }).body;
	it('is an image with its label', () =>
		expect(html({ label: 'Speed today' })).toMatch(/role="img"[^>]*aria-label="Speed today"/));
	it('is decorative without a label', () => expect(html({})).toContain('aria-hidden="true"'));
	it('fills by default and not when asked', () => {
		expect(html({})).toContain('class="fill');
		expect(html({ fill: false })).not.toContain('class="fill');
	});
	it('keeps its fixed height', () =>
		expect(html({ height: 46 })).toMatch(/height="46" viewBox="0 0 1000 46"/));
	it('draws extra series on one shared scale, with a legend naming each', () => {
		const h = html({
			values: [1, 2],
			name: 'Downloads',
			series: [{ values: [4, 4], name: 'Streams', color: 'var(--acc-live)' }]
		});
		expect(h.match(/class="line/g)).toHaveLength(2);
		expect(h).toContain('M0 71.5 L1000 48');
		expect(h).toContain('--chart-color: var(--acc-live)');
		const legend = [...h.matchAll(/<li[^>]*>.*?<\/span>\s*([^<]+?)\s*<\/li>/g)].map((m) => m[1]);
		expect(legend).toEqual(['Downloads', 'Streams']);
	});
	it('has no legend for one series', () =>
		expect(html({ name: 'Downloads' })).not.toContain('<ul'));
	it('writes x labels in order', () => {
		const labels = [
			...html({ labels: ['00:00', '12:00', 'now'] }).matchAll(/<span[^>]*>([^<]+)<\/span>/g)
		].map((m) => m[1]);
		expect(labels).toEqual(['00:00', '12:00', 'now']);
	});
});

describe('Sparkline', () => {
	it('is a small fixed-width chart', () => {
		const h = render(Sparkline, { props: { values: [1, 2], width: '80px' } }).body;
		expect(h).toContain('width: 80px');
		expect(h).toContain('height="28"');
	});
});

describe('BarChart', () => {
	const bars = [
		{ label: '4', value: 10 },
		{ label: '5', value: 20, marker: 'bad' as const, title: '5 Dec: 20 GB, 1 failed' },
		{ label: '6', value: 0 }
	];
	const html = (props: Record<string, unknown> = {}) =>
		render(BarChart, { props: { bars, label: 'GB per day', ...props } }).body;

	it('scales bars to the largest, with a 3px floor for empty days', () => {
		const heights = [...html().matchAll(/height: max\(3px, ([\d.]+)%\)/g)].map((m) => Number(m[1]));
		expect(heights).toEqual([50, 100, 0]);
	});
	it('stacks a second value on a bar, scaled to the tallest stack, with a legend', () => {
		const h = render(BarChart, {
			props: {
				bars: [
					{ label: '1', value: 10, stack: 10 },
					{ label: '2', value: 5 }
				],
				label: 'GB per day',
				name: 'Downloaded',
				stackName: 'Streamed'
			}
		}).body;
		const heights = [...h.matchAll(/height: max\(3px, ([\d.]+)%\)/g)].map((m) => Number(m[1]));
		expect(heights).toEqual([100, 25]);
		expect(
			[...h.matchAll(/class="stack[^"]*"[^>]*height: ([\d.]+)%/g)].map((m) => Number(m[1]))
		).toEqual([50]);
		expect(h).toContain('Streamed');
		expect(h).toContain('title="1: 10, stacked 10"');
	});
	it('has no legend without stacks', () =>
		expect(html({ name: 'a', stackName: 'b' })).not.toContain('<ul'));
	it('draws a marker only where asked, in its tone', () => {
		const h = html();
		expect(h.match(/class="marker/g)).toHaveLength(1);
		expect(h).toContain('background: var(--err)');
	});
	it('is one image without a click handler', () => {
		const h = html();
		expect(h).toMatch(/role="img"[^>]*aria-label="GB per day"/);
		expect(h).not.toContain('<button');
	});
	it('makes each bar a named button with onselect, marking the selected one', () => {
		const h = html({ onselect: () => {}, selected: 1 });
		expect(h.match(/<button/g)).toHaveLength(3);
		expect(h).toContain('aria-label="4: 10"');
		expect(h).toMatch(/aria-label="5 Dec: 20 GB, 1 failed" aria-pressed="true"/);
	});
});
