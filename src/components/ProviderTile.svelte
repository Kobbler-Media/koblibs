<script lang="ts">
	let {
		name,
		sub,
		checked,
		focusable,
		onselect
	}: { name: string; sub?: string; checked: boolean; focusable: boolean; onselect: () => void } =
		$props();
</script>

<button
	type="button"
	role="radio"
	aria-checked={checked}
	tabindex={focusable ? 0 : -1}
	class={['tile', { on: checked }]}
	onclick={onselect}
>
	<span class="name">{name}</span>
	{#if sub}<span class="sub">{sub}</span>{/if}
</button>

<style>
	.tile {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		justify-content: center;
		gap: 2px;
		min-height: 64px;
		padding: 14px 16px;
		border-radius: var(--r2);
		border: 1px solid var(--line-soft);
		background: var(--elev1);
		text-align: left;
		min-width: 0;
	}
	.tile:hover {
		border-color: var(--line);
	}
	.on,
	.on:hover {
		border-color: var(--action);
		background: color-mix(in srgb, var(--action) 10%, var(--elev1));
	}
	.name {
		font-weight: 600;
		color: var(--text-hi);
		max-width: 100%;
		overflow-wrap: anywhere;
	}
	.sub {
		font-size: var(--fs-xs);
		color: var(--text-lo);
	}
</style>
