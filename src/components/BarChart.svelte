<script lang="ts">
	import { barFractions } from '../utils/chart';
	import { toneColor, type Tone } from './tone';

	export type Bar = {
		label: string;
		value: number;
		/** A dot above the bar, e.g. 'bad' on a day with a failure. */
		marker?: Tone;
		/** Spoken and shown on hover; say what the marker means here. Defaults to "label: value". */
		title?: string;
		/** A second value stacked on top in `stackColor`. */
		stack?: number;
	};

	let {
		bars,
		label,
		height = 178,
		max,
		color = 'var(--acc-down)',
		stackColor = 'var(--acc-live)',
		name,
		stackName,
		selected,
		onselect
	}: {
		bars: Bar[];
		label: string;
		height?: number;
		max?: number;
		color?: string;
		stackColor?: string;
		/** Legend names for `value` and `stack`, shown while any bar has a stack. */
		name?: string;
		stackName?: string;
		/** Index of the bar to highlight. */
		selected?: number;
		/** Makes every bar a button. */
		onselect?: (bar: Bar, index: number) => void;
	} = $props();

	const total = (b: Bar) => b.value + Math.max(0, b.stack ?? 0);
	const fractions = $derived(barFractions(bars.map(total), max));
	const stacked = $derived(bars.some((b) => (b.stack ?? 0) > 0));
	const title = (b: Bar) =>
		b.title ??
		`${b.label}: ${b.value.toLocaleString()}${b.stack ? `, stacked ${b.stack.toLocaleString()}` : ''}`;
</script>

{#snippet column(b: Bar, i: number)}
	<span class="plot">
		<span
			class="bar"
			class:empty={fractions[i] === 0}
			style:height="max(3px, {fractions[i] * 100}%)"
		>
			{#if b.stack && total(b) > 0}<span class="stack" style:height="{(b.stack / total(b)) * 100}%"
				></span>{/if}
			{#if b.marker}<span class="marker" style:background={toneColor(b.marker)}></span>{/if}
		</span>
	</span>
	<span class="lbl" aria-hidden="true">{b.label}</span>
{/snippet}

<div
	class="bars"
	style:height="{height}px"
	style:--bar-color={color}
	style:--stack-color={stackColor}
	role={onselect ? 'group' : 'img'}
	aria-label={label}
>
	{#each bars as b, i (i)}
		{#if onselect}
			<button
				type="button"
				class="col"
				class:on={selected === i}
				title={title(b)}
				aria-label={title(b)}
				aria-pressed={selected === i}
				onclick={() => onselect(b, i)}
			>
				{@render column(b, i)}
			</button>
		{:else}
			<span class="col" class:on={selected === i} title={title(b)}>{@render column(b, i)}</span>
		{/if}
	{/each}
</div>
{#if stacked && name && stackName}
	<ul class="legend">
		<li><span class="swatch" style:background={color}></span> {name}</li>
		<li><span class="swatch" style:background={stackColor}></span> {stackName}</li>
	</ul>
{/if}

<style>
	.bars {
		display: flex;
		align-items: stretch;
		gap: clamp(3px, 0.8vw, 8px);
		min-width: 0;
	}
	.col {
		flex: 1 1 0;
		min-width: 0;
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 6px;
		border-radius: var(--r1);
	}
	button.col:hover .bar,
	.col.on .bar {
		opacity: 1;
	}
	.plot {
		flex: 1;
		width: 100%;
		display: flex;
		align-items: flex-end;
		/* room for a marker over a full-height bar */
		padding-top: 14px;
	}
	.bar {
		position: relative;
		width: 100%;
		border-radius: 6px 6px 3px 3px;
		background: var(--bar-color);
		opacity: 0.75;
	}
	.bar.empty {
		background: var(--elev3);
	}
	.stack {
		position: absolute;
		top: 0;
		left: 0;
		right: 0;
		border-radius: inherit;
		background: var(--stack-color);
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
	}
	.marker {
		position: absolute;
		top: -14px;
		left: 50%;
		transform: translateX(-50%);
		width: 8px;
		height: 8px;
		border-radius: 50%;
	}
	.lbl {
		font-size: var(--fs-xs);
		color: var(--text-lo);
		line-height: 1;
		white-space: nowrap;
	}
	.col.on .lbl {
		color: var(--text-hi);
		font-weight: 650;
	}
</style>
