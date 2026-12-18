<script lang="ts">
	import type { Snippet } from 'svelte';
	import { registerOverlay, unregisterOverlay } from '../stores/overlay.svelte';
	import { uid } from '../utils/uid';

	let {
		title,
		detail,
		onClose,
		children
	}: { title: string; detail?: string; onClose: () => void; children: Snippet } = $props();

	const id = `sheet-${uid()}`;
	let el = $state<HTMLDivElement>();

	$effect(() => {
		registerOverlay(id, onClose);
		const back = document.activeElement as HTMLElement | null;
		queueMicrotask(() =>
			el?.querySelector<HTMLElement>('[role="menuitem"]:not([disabled])')?.focus()
		);
		return () => {
			unregisterOverlay(id);
			back?.focus?.();
		};
	});
</script>

<button class="backdrop" type="button" aria-label="Close" onclick={onClose}></button>
<!-- svelte-ignore a11y_click_events_have_key_events -->
<div
	bind:this={el}
	class="sheet"
	role="menu"
	tabindex="-1"
	aria-label={title}
	onclick={(e) => {
		if ((e.target as HTMLElement).closest('[role="menuitem"]')) onClose();
	}}
>
	<span class="grip" aria-hidden="true"></span>
	<p class="title">{title}</p>
	{#if detail}<p class="detail">{detail}</p>{/if}
	{@render children()}
	<button type="button" class="btn btn-quiet cancel" onclick={onClose}>Cancel</button>
</div>

<style>
	.backdrop {
		position: fixed;
		inset: 0;
		z-index: var(--z-modal);
		background: var(--scrim);
	}
	.sheet {
		position: fixed;
		inset: auto 0 0 0;
		z-index: calc(var(--z-modal) + 1);
		display: flex;
		flex-direction: column;
		max-height: 80dvh;
		overflow-y: auto;
		padding: 8px 12px calc(12px + env(safe-area-inset-bottom, 0px));
		border-radius: var(--r4) var(--r4) 0 0;
		background: var(--elev1);
		border-top: 1px solid var(--line-soft);
		box-shadow: var(--shadow-lift);
		animation: rise 0.18s var(--ease);
	}
	@keyframes rise {
		from {
			transform: translateY(24px);
			opacity: 0;
		}
	}
	.grip {
		align-self: center;
		width: 40px;
		height: 4px;
		margin-bottom: 10px;
		border-radius: var(--pill);
		background: var(--line);
	}
	.title {
		margin: 0 8px;
		font-weight: 700;
		font-size: var(--fs-lg);
	}
	.detail {
		margin: 2px 8px 8px;
		font-size: var(--fs-sm);
		color: var(--text-lo);
	}
	.sheet :global([role='menuitem']) {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		justify-content: center;
		gap: 2px;
		width: 100%;
		min-height: 56px;
		padding: 6px 12px;
		border-radius: var(--r2);
		text-align: left;
		font-size: var(--fs-md);
		font-weight: 600;
		color: var(--text-hi);
	}
	.sheet :global([role='menuitem']:hover),
	.sheet :global([role='menuitem']:focus-visible) {
		background: var(--elev2);
		outline: none;
	}
	.sheet :global([role='menuitem'][disabled]) {
		color: var(--text-xlo);
	}
	.sheet :global([role='menuitem'].danger:not([disabled])) {
		color: var(--err);
	}
	.sheet :global([role='menuitem'] .hint) {
		font-size: var(--fs-sm);
		font-weight: 400;
		color: var(--text-lo);
	}
	.sheet :global(hr) {
		border: 0;
		border-top: 1px solid var(--line-soft);
		margin: 6px 4px;
	}
	.cancel {
		margin-top: 8px;
		justify-content: center;
	}
</style>
