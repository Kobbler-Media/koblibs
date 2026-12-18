<script lang="ts">
	import { areaPath, chartPoints, linePath, peak } from '../utils/chart';

	type Series = { values: number[]; name: string; color: string };

	let {
		values,
		label,
		height = 96,
		fill = true,
		labels = [],
		max,
		color = 'var(--acc-down)',
		name,
		series = []
	}: {
		values: number[];
		/** What the chart shows, for screen readers. Without one the chart is decorative. */
		label?: string;
		height?: number;
		fill?: boolean;
		/** Spread evenly under the chart: the ends and quarters, say. */
		labels?: string[];
		/** Value at the top edge; defaults to the largest value of every series. */
		max?: number;
		/** A colour token, e.g. var(--acc-down). */
		color?: string;
		/** The legend name of `values`, shown once there are extra series. */
		name?: string;
		/** More series drawn over `values` on the same scale. */
		series?: Series[];
	} = $props();

	// A fixed virtual width stretched to the container; strokes stay crisp via non-scaling-stroke.
	const W = 1000;
	const top = $derived(max ?? peak([...values, ...series.flatMap((s) => s.values)]));
	const drawn = $derived(
		[{ values, name: name ?? '', color }, ...series].map((s) => ({
			...s,
			points: chartPoints(s.values, W, height, { max: top })
		}))
	);
</script>

<div class="chart" style:--chart-color={color}>
	<svg
		width="100%"
		{height}
		viewBox="0 0 {W} {height}"
		preserveAspectRatio="none"
		role={label ? 'img' : undefined}
		aria-label={label}
		aria-hidden={label ? undefined : 'true'}
	>
		{#each drawn as s, i (i)}
			<g style:--chart-color={s.color}>
				{#if fill}<path class="fill" d={areaPath(s.points, height)} />{/if}
				<path class="line" d={linePath(s.points)} vector-effect="non-scaling-stroke" />
			</g>
		{/each}
	</svg>
	{#if labels.length}
		<div class="x" aria-hidden="true">
			{#each labels as l, i (i)}<span>{l}</span>{/each}
		</div>
	{/if}
	{#if series.length}
		<ul class="legend">
			{#each drawn as s, i (i)}
				<li><span class="swatch" style:--chart-color={s.color}></span> {s.name}</li>
			{/each}
		</ul>
	{/if}
</div>

<style>
	.chart {
		min-width: 0;
	}
	svg {
		display: block;
		overflow: visible;
	}
	.fill {
		fill: var(--chart-color);
		fill-opacity: 0.14;
	}
	.line {
		fill: none;
		stroke: var(--chart-color);
		stroke-width: 2;
		stroke-linejoin: round;
		stroke-linecap: round;
	}
	.x {
		display: flex;
		justify-content: space-between;
		gap: 8px;
		margin-top: 6px;
		font-size: var(--fs-xs);
		color: var(--text-lo);
	}
	.legend {
		display: flex;
		flex-wrap: wrap;
		gap: 4px 16px;
		margin: 8px 0 0;
		padding: 0;
		list-style: none;
		font-size: var(--fs-xs);
		color: var(--text-md);
	}
	.legend li {
		display: inline-flex;
		align-items: center;
		gap: 6px;
	}
	.swatch {
		width: 10px;
		height: 3px;
		border-radius: var(--pill);
		background: var(--chart-color);
	}
</style>
