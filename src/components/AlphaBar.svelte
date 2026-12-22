<script lang="ts">
	import { letterAt, letterKeys, letterMarks } from '../utils/alphabet';
	import { moveIndex } from '../utils/roving';

	/** A to Z down the right edge of the screen. Set `--alpha-top` and `--alpha-bottom` to clear fixed bars. */
	let {
		letters,
		current = null,
		onjump
	}: {
		letters: string[];
		/** The letter at the top of the view. */
		current?: string | null;
		onjump: (letter: string) => void;
	} = $props();

	/** Dragging passes over letters faster than lists load. */
	const SETTLE_MS = 110;

	const keys = $derived(letterKeys(letters));
	let strip = $state<HTMLElement>();
	let height = $state(600);
	let dragging = $state<string | null>(null);
	let timer: ReturnType<typeof setTimeout> | undefined;
	let sent: string | null = null;

	const marks = $derived(letterMarks(keys.length, height));
	const shown = $derived(dragging ?? current);
	const index = $derived(keys.findIndex((k) => k.letter === shown));
	const tabStop = $derived(index >= 0 ? index : keys.findIndex((k) => k.enabled));

	$effect(() => () => clearTimeout(timer));

	function send(letter: string) {
		clearTimeout(timer);
		if (sent === letter) return;
		sent = letter;
		onjump(letter);
	}

	function point(e: PointerEvent) {
		if (!strip) return;
		const box = strip.getBoundingClientRect();
		const letter = letterAt(e.clientY - box.top, box.height, keys);
		if (!letter || letter === dragging) return;
		dragging = letter;
		clearTimeout(timer);
		timer = setTimeout(() => send(letter), SETTLE_MS);
	}

	function down(e: PointerEvent) {
		if (e.button !== 0) return;
		e.preventDefault();
		sent = null;
		strip?.setPointerCapture(e.pointerId);
		point(e);
	}

	function up() {
		if (dragging) send(dragging);
		dragging = null;
	}

	function keydown(e: KeyboardEvent) {
		const on = keys.filter((k) => k.enabled);
		const at = on.findIndex((k) => k.label === (e.target as HTMLElement).ariaLabel);
		const to = moveIndex(at, on.length, e.key);
		if (to === null) return;
		e.preventDefault();
		strip?.querySelector<HTMLElement>(`[aria-label="${on[to].label}"]`)?.focus();
	}
</script>

<nav class={['alpha', { dragging: !!dragging }]} aria-label="Jump to letter">
	<!-- The keys inside work the same from a keyboard. -->
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div
		bind:this={strip}
		bind:clientHeight={height}
		class="strip"
		onpointerdown={down}
		onpointermove={(e) => dragging && point(e)}
		onpointerup={up}
		onpointercancel={() => {
			clearTimeout(timer);
			dragging = null;
		}}
		onkeydown={keydown}
	>
		{#each keys as k, i (k.letter)}
			<button
				type="button"
				disabled={!k.enabled}
				tabindex={i === tabStop ? 0 : -1}
				aria-label={k.label}
				aria-current={k.letter === shown ? 'true' : undefined}
				onclick={(e) => e.detail === 0 && onjump(k.letter)}
			>
				{#if marks[i] === 'letter' || k.letter === shown}{k.letter}{:else if marks[i] === 'dot'}<i
					></i>{/if}
			</button>
		{/each}
		{#if dragging}
			<span class="bubble" style:top="{((index + 0.5) / keys.length) * 100}%" aria-hidden="true">
				{dragging}
			</span>
		{/if}
	</div>
</nav>

<style>
	.alpha {
		position: fixed;
		top: calc(var(--alpha-top, 0px) + 8px);
		bottom: calc(var(--alpha-bottom, 0px) + 8px);
		right: 4px;
		z-index: var(--z-content);
		display: flex;
		align-items: center;
		pointer-events: none;
	}
	.strip {
		position: relative;
		display: flex;
		flex-direction: column;
		width: 26px;
		height: min(100%, 27 * 24px);
		pointer-events: auto;
		touch-action: none;
		user-select: none;
		cursor: pointer;
	}
	button {
		flex: 1 1 0;
		min-height: 0;
		display: grid;
		place-items: center;
		font-size: 11px;
		font-weight: 650;
		line-height: 1;
		color: var(--text-md);
		overflow: visible;
	}
	button:hover:not(:disabled) {
		color: var(--text-hi);
	}
	button:disabled {
		color: var(--text-lo);
		opacity: 0.4;
	}
	button[aria-current] {
		color: var(--action);
		font-size: 14px;
		font-weight: 800;
		opacity: 1;
	}
	i {
		width: 3px;
		height: 3px;
		border-radius: 50%;
		background: var(--text-lo);
	}
	.bubble {
		position: absolute;
		right: calc(100% + 12px);
		width: 60px;
		height: 60px;
		display: grid;
		place-items: center;
		transform: translateY(-50%);
		border-radius: 50%;
		background: var(--elev3);
		border: 1px solid var(--line);
		box-shadow: var(--shadow-lift);
		color: var(--text-hi);
		font-size: 28px;
		font-weight: 700;
		pointer-events: none;
	}
	@media (max-width: 699px) {
		.alpha {
			right: 0;
		}
		.strip {
			width: 22px;
		}
		button {
			font-size: 10px;
		}
	}
</style>
