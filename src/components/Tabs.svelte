<script lang="ts">
	let {
		tabs,
		value = $bindable(),
		label
	}: {
		tabs: { id: string; label: string; count?: number }[];
		value: string;
		label: string;
	} = $props();

	function onKeydown(e: KeyboardEvent) {
		const i = tabs.findIndex((t) => t.id === value);
		let j: number;
		if (e.key === 'ArrowRight') j = (i + 1) % tabs.length;
		else if (e.key === 'ArrowLeft') j = (i - 1 + tabs.length) % tabs.length;
		else return;
		e.preventDefault();
		value = tabs[j].id;
		(e.currentTarget as HTMLElement).querySelectorAll<HTMLElement>('[role=tab]')[j]?.focus();
	}
</script>

<div class="tabs" role="tablist" aria-label={label} tabindex="-1" onkeydown={onKeydown}>
	{#each tabs as t (t.id)}
		<button
			role="tab"
			id="tab-{t.id}"
			aria-selected={value === t.id}
			aria-controls="panel-{t.id}"
			tabindex={value === t.id ? 0 : -1}
			class={{ on: value === t.id }}
			onclick={() => (value = t.id)}
		>
			{t.label}{#if t.count}<span class="count">{t.count.toLocaleString()}</span>{/if}
		</button>
	{/each}
</div>

<style>
	.tabs {
		display: flex;
		gap: 4px;
		padding: 0 var(--gutter, 0);
		border-bottom: 1px solid var(--line-soft);
		overflow-x: auto;
		scrollbar-width: none;
	}
	button {
		height: 48px;
		padding: 0 16px;
		font-weight: 650;
		color: var(--text-lo);
		border-bottom: 2px solid transparent;
		margin-bottom: -1px;
		white-space: nowrap;
	}
	button:hover {
		color: var(--text-hi);
	}
	button.on {
		color: var(--text-hi);
		border-bottom-color: var(--action);
	}
	.count {
		margin-left: 8px;
		padding: 2px 8px;
		border-radius: var(--pill);
		background: var(--action);
		color: var(--on-action);
		font-size: var(--fs-xs);
		font-weight: 700;
	}
</style>
