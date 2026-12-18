<script lang="ts">
	import { clampScore, scoreTone } from '../utils/score';
	import { toneColor, type Tone } from './tone';

	let { value, tone, label = 'Score' }: { value: number; tone?: Tone; label?: string } = $props();

	const score = $derived(clampScore(value));
	const color = $derived(toneColor(tone ?? scoreTone(score)));
</script>

<span
	class="score"
	role="meter"
	aria-label={label}
	aria-valuemin={0}
	aria-valuemax={100}
	aria-valuenow={score}
	aria-valuetext="{score} out of 100"
>
	<span class="track">
		<span class="fill" style:width="{score}%" style:background={color}></span>
	</span>
	<b aria-hidden="true">{score}</b>
</span>

<style>
	.score {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 120px;
	}
	.track {
		flex: 1;
		height: 6px;
		border-radius: var(--pill);
		background: var(--elev3);
		overflow: hidden;
	}
	.fill {
		display: block;
		height: 100%;
		border-radius: inherit;
	}
	b {
		width: 28px;
		text-align: right;
		font-family: var(--font-display);
		font-size: var(--fs-sm);
		font-variant-numeric: tabular-nums;
	}
</style>
