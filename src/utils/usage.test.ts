import { describe, expect, it } from 'vitest';
import { render } from 'svelte/server';
import UsageMeter from '../components/UsageMeter.svelte';
import { usageFraction, usageTone } from './usage';

describe('usage', () => {
	it.each<[number, number, number]>([
		[111, 2500, 0.0444],
		[0, 0, 0],
		[50, -1, 0],
		[3000, 2500, 1],
		[-5, 10, 0],
		[NaN, 10, 0]
	])('usageFraction(%s, %s) = %s', (used, max, want) =>
		expect(usageFraction(used, max)).toBeCloseTo(want, 4)
	);

	it.each<[number, string]>([
		[0, 'busy'],
		[0.89, 'busy'],
		[0.9, 'warn'],
		[1, 'bad']
	])('usageTone(%s) = %s', (f, want) => expect(usageTone(f)).toBe(want));

	it('says the count as a meter', () => {
		const { body } = render(UsageMeter, {
			props: { used: 111, max: 2500, label: 'Searches today', unit: 'today' }
		});
		expect(body).toContain('role="meter"');
		expect(body).toContain('aria-valuetext="111 of 2,500 today"');
		expect(body).toContain('width: 4.44%');
	});

	it('writes the count with a given format', () => {
		const { body } = render(UsageMeter, {
			props: { used: 3, max: 10, label: 'Allowance', format: (n: number) => `${n} GB` }
		});
		expect(body).toContain('aria-valuetext="3 GB of 10 GB"');
	});
});
