<script lang="ts">
	import { toggleValue } from '../utils/tags';

	let {
		options,
		value = $bindable([]),
		label,
		disabled = false,
		onchange
	}: {
		options: { value: string; label: string }[];
		/** The picked values, any number of them. */
		value: string[];
		label: string;
		disabled?: boolean;
		onchange?: (value: string[]) => void;
	} = $props();

	function flip(v: string) {
		value = toggleValue(value, v);
		onchange?.(value);
	}
</script>

<div class="chips" role="group" aria-label={label}>
	{#each options as o (o.value)}
		<button
			type="button"
			aria-pressed={value.includes(o.value)}
			{disabled}
			onclick={() => flip(o.value)}
		>
			{o.label}
		</button>
	{/each}
</div>

<style>
	.chips {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}
	button {
		position: relative;
		height: 30px;
		padding: 0 12px;
		border-radius: var(--pill);
		background: var(--elev2);
		font-size: var(--fs-sm);
		font-weight: 550;
		color: var(--text-md);
	}
	button::after {
		content: '';
		position: absolute;
		inset: calc((var(--hit) - 30px) / -2) -3px;
	}
	button:hover:not(:disabled) {
		color: var(--text-hi);
	}
	button[aria-pressed='true'] {
		background: color-mix(in srgb, var(--action) 18%, var(--elev2));
		color: var(--text-hi);
	}
	button:disabled {
		opacity: 0.5;
		cursor: default;
	}
</style>
