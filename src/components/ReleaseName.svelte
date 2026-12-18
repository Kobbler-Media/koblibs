<script lang="ts">
	import { splitRelease, type ReleaseSpan } from '../utils/release-spans';

	let {
		spans,
		name = '',
		matched = [],
		unplaced = [],
		legend = true,
		matchedLabel = 'matched',
		unplacedLabel = "we couldn't place these words"
	}: {
		/** Ready-made spans (from the API); otherwise name is split using matched and unplaced. */
		spans?: ReleaseSpan[];
		name?: string;
		matched?: string[];
		unplaced?: string[];
		legend?: boolean;
		matchedLabel?: string;
		unplacedLabel?: string;
	} = $props();

	const parts = $derived(spans ?? splitRelease(name, matched, unplaced));
	const has = $derived({
		matched: parts.some((p) => p.state === 'matched'),
		unplaced: parts.some((p) => p.state === 'unplaced')
	});
</script>

<div class="release">
	<p class="name">
		{#each parts as p, i (i)}{#if p.state === 'plain'}{p.text}{:else}<mark class={p.state}>
					{p.text}
				</mark>{/if}{/each}
	</p>
	{#if legend && (has.matched || has.unplaced)}
		<p class="legend">
			{#if has.matched}<span><i class="matched"></i>{matchedLabel}</span>{/if}
			{#if has.unplaced}<span><i class="unplaced"></i>{unplacedLabel}</span>{/if}
		</p>
	{/if}
</div>

<style>
	.release {
		display: flex;
		flex-direction: column;
		gap: 8px;
		min-width: 0;
	}
	p {
		margin: 0;
	}
	.name {
		padding: 12px 14px;
		border-radius: var(--r2);
		border: 1px solid var(--line-soft);
		background: var(--bg);
		font-size: var(--fs-sm);
		line-height: 1.9;
		overflow-wrap: anywhere;
		color: var(--text-md);
	}
	mark {
		padding: 0 3px;
		border-radius: 4px;
		color: var(--text-hi);
	}
	mark.matched {
		background: color-mix(in srgb, var(--ok) 22%, transparent);
	}
	mark.unplaced {
		background: color-mix(in srgb, var(--warn) 24%, transparent);
	}
	.legend {
		display: flex;
		flex-wrap: wrap;
		gap: 6px 14px;
		font-size: var(--fs-xs);
		color: var(--text-lo);
	}
	.legend span {
		display: inline-flex;
		align-items: center;
		gap: 6px;
	}
	.legend i {
		width: 10px;
		height: 10px;
		border-radius: 3px;
	}
	i.matched {
		background: color-mix(in srgb, var(--ok) 50%, transparent);
	}
	i.unplaced {
		background: color-mix(in srgb, var(--warn) 55%, transparent);
	}
</style>
