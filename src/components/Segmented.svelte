<script lang="ts">
	import { moveIndex } from '../utils/roving';

	let {
		options,
		value = $bindable(),
		label,
		disabled = false,
		onchange
	}: {
		options: { value: string; label: string }[];
		value: string;
		label: string;
		disabled?: boolean;
		onchange?: (value: string) => void;
	} = $props();

	const current = $derived(options.findIndex((o) => o.value === value));

	function pick(v: string) {
		if (v === value) return;
		value = v;
		onchange?.(v);
	}

	function onkeydown(e: KeyboardEvent) {
		const j = moveIndex(current, options.length, e.key);
		if (j === null || disabled) return;
		e.preventDefault();
		pick(options[j].value);
		(e.currentTarget as HTMLElement).querySelectorAll<HTMLElement>('[role=radio]')[j]?.focus();
	}
</script>

<div class="seg-bar" role="radiogroup" aria-label={label} tabindex="-1" {onkeydown}>
	{#each options as o, i (o.value)}
		<button
			type="button"
			role="radio"
			aria-checked={o.value === value}
			tabindex={(current < 0 ? i === 0 : i === current) ? 0 : -1}
			{disabled}
			onclick={() => pick(o.value)}
		>
			{o.label}
		</button>
	{/each}
</div>

<style>
	.seg-bar {
		max-width: 100%;
	}
</style>
