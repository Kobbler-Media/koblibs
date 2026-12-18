<script lang="ts">
	import ProviderTile from './ProviderTile.svelte';
	import { moveIndex } from '../utils/roving';

	export type Provider = { id: string; name: string; sub?: string };

	let {
		items,
		value = $bindable(),
		label,
		other = { id: 'other', name: 'Something else', sub: 'Type the details yourself' },
		onchange
	}: {
		items: Provider[];
		/** The chosen id, or undefined before a choice. */
		value?: string;
		label: string;
		/** The last tile, for anything not in the list; null leaves it out. */
		other?: Provider | null;
		onchange?: (id: string) => void;
	} = $props();

	const all = $derived(other ? [...items, other] : items);
	const current = $derived(all.findIndex((p) => p.id === value));

	function pick(id: string) {
		value = id;
		onchange?.(id);
	}

	function onkeydown(e: KeyboardEvent) {
		const j = moveIndex(current, all.length, e.key);
		if (j === null) return;
		e.preventDefault();
		pick(all[j].id);
		(e.currentTarget as HTMLElement).querySelectorAll<HTMLElement>('[role=radio]')[j]?.focus();
	}
</script>

<div class="grid" role="radiogroup" aria-label={label} tabindex="-1" {onkeydown}>
	{#each all as p, i (p.id)}
		<ProviderTile
			name={p.name}
			sub={p.sub}
			checked={p.id === value}
			focusable={current < 0 ? i === 0 : i === current}
			onselect={() => pick(p.id)}
		/>
	{/each}
</div>

<style>
	.grid {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(min(100%, 160px), 1fr));
		gap: 10px;
	}
</style>
