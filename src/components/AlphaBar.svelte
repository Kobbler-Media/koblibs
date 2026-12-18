<script lang="ts">
	import { letterKeys } from '../utils/alphabet';

	let {
		letters,
		busy = false,
		onjump
	}: { letters: string[]; busy?: boolean; onjump: (letter: string | null) => void } = $props();
	const keys = $derived(letterKeys(letters));
</script>

<nav class="alpha" aria-label="Jump to letter">
	<button disabled={busy} onclick={() => onjump(null)} aria-label="Back to the start">Top</button>
	{#each keys as k (k.letter)}
		<button
			disabled={busy || !k.enabled}
			onclick={() => onjump(k.letter)}
			aria-label={k.label === k.letter ? undefined : k.label}
		>
			{k.letter}
		</button>
	{/each}
</nav>

<style>
	.alpha {
		display: flex;
		flex-wrap: wrap;
		margin-bottom: 8px;
	}
	/* The chip is drawn by ::before so the button itself can be the 44px target. */
	button {
		position: relative;
		isolation: isolate;
		min-width: 36px;
		height: var(--hit);
		padding: 0 8px;
		font-size: var(--fs-sm);
		font-weight: 650;
		color: var(--text-md);
	}
	button::before {
		content: '';
		position: absolute;
		inset: 6px 2px;
		z-index: -1;
		border-radius: var(--r1);
	}
	button:hover:not(:disabled) {
		color: var(--text-hi);
	}
	button:hover:not(:disabled)::before {
		background: var(--elev2);
	}
	button:disabled {
		color: var(--text-lo);
		opacity: 0.45;
		cursor: default;
	}
	@media (pointer: coarse) {
		button {
			min-width: var(--hit);
		}
	}
	@media (max-width: 699px) {
		.alpha {
			flex-wrap: nowrap;
			overflow-x: auto;
			scrollbar-width: none;
		}
		button {
			flex: none;
			min-width: var(--hit);
		}
	}
</style>
