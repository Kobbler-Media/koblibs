<script lang="ts">
	let {
		value,
		unit,
		label,
		plain = false
	}: {
		/** Already formatted: "6.7 GB", "1m 26s". */
		value: string;
		/** Smaller text after the value, e.g. "MB/s". */
		unit?: string;
		label: string;
		/** No card around it, for a row of numbers inside another card. */
		plain?: boolean;
	} = $props();
</script>

<div class={['stat', { card: !plain }]}>
	<p class="value">
		{value}{#if unit}<span class="unit">{` ${unit}`}</span>{/if}
	</p>
	<p class="label">{label}</p>
</div>

<style>
	.stat {
		min-width: 0;
	}
	.card {
		padding: 16px 20px;
		border-radius: var(--r3);
		border: 1px solid var(--line-soft);
		background: var(--elev1);
	}
	p {
		margin: 0;
	}
	.value {
		font-family: var(--font-display);
		font-weight: 650;
		font-size: var(--fs-2xl);
		line-height: 1.15;
		font-variant-numeric: tabular-nums;
		color: var(--text-hi);
		overflow-wrap: anywhere;
	}
	.unit {
		font-family: var(--font);
		font-weight: 400;
		font-size: var(--fs-sm);
		color: var(--text-lo);
	}
	.label {
		font-size: var(--fs-sm);
		color: var(--text-lo);
	}
	.stat:not(.card) .label {
		font-size: var(--fs-xs);
	}
	@media (max-width: 719.98px) {
		.value {
			font-size: 22px;
		}
	}
</style>
