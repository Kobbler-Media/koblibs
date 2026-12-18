export type Point = [x: number, y: number];

const clean = (v: number) => (Number.isFinite(v) && v > 0 ? v : 0);

/** The value that reaches the top of the chart: the given max, else the largest value, never 0. */
export function peak(values: number[], max?: number): number {
	const m = max ?? values.reduce((a, v) => Math.max(a, clean(v)), 0);
	return m > 0 ? m : 1;
}

/** Values spread evenly across width, 0 at the bottom; pad keeps a stroke on the edge visible. */
export function chartPoints(
	values: number[],
	width: number,
	height: number,
	{ max, pad = 1 }: { max?: number; pad?: number } = {}
): Point[] {
	if (values.length === 0) return [];
	const m = peak(values, max);
	const ys = values.map((v) => pad + (1 - Math.min(clean(v), m) / m) * (height - 2 * pad));
	if (ys.length === 1)
		return [
			[0, ys[0]],
			[width, ys[0]]
		];
	const step = width / (ys.length - 1);
	return ys.map((y, i) => [i * step, y]);
}

const r = (n: number) => Math.round(n * 10) / 10;

export const linePath = (points: Point[]): string =>
	points.map(([x, y], i) => `${i ? 'L' : 'M'}${r(x)} ${r(y)}`).join(' ');

export function areaPath(points: Point[], height: number): string {
	if (points.length === 0) return '';
	return `${linePath(points)} L${r(points[points.length - 1][0])} ${height} L${r(points[0][0])} ${height} Z`;
}

/** Each value as a share of the peak, 0..1. */
export function barFractions(values: number[], max?: number): number[] {
	const m = peak(values, max);
	return values.map((v) => Math.min(clean(v), m) / m);
}
