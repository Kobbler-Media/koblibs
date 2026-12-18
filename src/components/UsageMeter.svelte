<script lang="ts">
	import { usageFraction, usageTone } from '../utils/usage';
	import { toneColor } from './tone';

	let {
		used,
		max,
		label,
		unit = '',
		format = (n: number) => n.toLocaleString()
	}: {
		used: number;
		max: number;
		label: string;
		/** "today", "this month"… after the count. */ unit?: string;
		format?: (n: number) => string;
	} = $props();

	const frac = $derived(usageFraction(used, max));
	const text = $derived(`${format(used)} of ${format(max)}${unit ? ` ${unit}` : ''}`);
</script>

<span
	class="usage"
	role="meter"
	aria-label={label}
	aria-valuemin={0}
	aria-valuemax={max}
	aria-valuenow={Math.min(used, max)}
	aria-valuetext={text}
>
	<span class="track">
		<span class="fill" style:width="{frac * 100}%" style:background={toneColor(usageTone(frac))}
		></span>
	</span>
	<span class="text" aria-hidden="true">{text}</span>
</span>

<style>
	.usage {
		display: inline-flex;
		flex-direction: column;
		gap: 4px;
		min-width: 120px;
	}
	.track {
		height: 4px;
		border-radius: var(--pill);
		background: var(--elev3);
		overflow: hidden;
	}
	.fill {
		display: block;
		height: 100%;
		border-radius: inherit;
	}
	.text {
		font-size: var(--fs-xs);
		color: var(--text-lo);
		font-variant-numeric: tabular-nums;
	}
</style>
