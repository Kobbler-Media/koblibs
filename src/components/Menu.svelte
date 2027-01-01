<script lang="ts">
	import { tick, type Snippet } from 'svelte';
	import { registerOverlay, unregisterOverlay } from '../stores/overlay.svelte';
	import { uid } from '../utils/uid';

	interface Props {
		open: boolean;
		onClose: () => void;
		align?: 'start' | 'end';
		placement?: 'below' | 'above';
		width?: string;
		label: string;
		children: Snippet;
	}

	let {
		open,
		onClose,
		align = 'end',
		placement = 'below',
		width = '270px',
		label,
		children
	}: Props = $props();

	const id = `menu-${uid()}`;
	let el = $state<HTMLDivElement>();
	let lifted = $state(false);

	function items(): HTMLElement[] {
		return el ? [...el.querySelectorAll<HTMLElement>('[role="menuitem"]:not([disabled])')] : [];
	}

	/* Laid out in place first, then lifted into the top layer at that spot: a menu inside a
	   stacking context (the detail hero) otherwise paints, and takes clicks, under what follows it. */
	$effect(() => {
		if (!open) return;
		registerOverlay(id, onClose, { lock: false });
		let offset = { x: 0, y: 0 };
		const place = () => {
			const anchor = el?.parentElement?.getBoundingClientRect();
			if (!el || !anchor) return;
			const left = Math.min(Math.max(8, anchor.left + offset.x), innerWidth - 8 - el.offsetWidth);
			el.style.left = `${left}px`;
			el.style.top = `${anchor.top + offset.y}px`;
		};
		// Only once it is in the top layer: one that sticks out sideways before that makes a phone
		// report a taller window.
		const flip = () => {
			const anchor = el?.parentElement?.getBoundingClientRect();
			if (!el || !anchor) return;
			const height = el.offsetHeight;
			const bottom = innerHeight - 8;
			if (anchor.top + offset.y + height <= bottom) return;
			const above = -height - 8;
			offset.y = anchor.top + above > 8 ? above : Math.max(8, bottom - height) - anchor.top;
			place();
		};
		queueMicrotask(async () => {
			const anchor = el?.parentElement?.getBoundingClientRect();
			if (!el || !anchor) return;
			const r = el.getBoundingClientRect();
			offset = { x: r.left - anchor.left, y: r.top - anchor.top };
			lifted = true;
			await tick();
			el?.showPopover();
			place();
			flip();
			items()[0]?.focus({ preventScroll: true });
		});
		const onDown = (e: PointerEvent) => {
			const anchor = el?.parentElement;
			if (anchor && !anchor.contains(e.target as Node)) onClose();
		};
		document.addEventListener('pointerdown', onDown, true);
		addEventListener('scroll', place, { capture: true, passive: true });
		addEventListener('resize', place);
		return () => {
			lifted = false;
			unregisterOverlay(id);
			document.removeEventListener('pointerdown', onDown, true);
			removeEventListener('scroll', place, { capture: true });
			removeEventListener('resize', place);
		};
	});

	function onKeydown(e: KeyboardEvent) {
		const list = items();
		const i = list.indexOf(document.activeElement as HTMLElement);
		if (e.key === 'ArrowDown') list[(i + 1) % list.length]?.focus();
		else if (e.key === 'ArrowUp') list[(i - 1 + list.length) % list.length]?.focus();
		else if (e.key === 'Home') list[0]?.focus();
		else if (e.key === 'End') list[list.length - 1]?.focus();
		else if (e.key === 'Tab') onClose();
		else return;
		e.preventDefault();
	}
</script>

{#if open}
	<div
		bind:this={el}
		class="menu {align} {placement}"
		popover={lifted ? 'manual' : undefined}
		role="menu"
		tabindex="-1"
		aria-label={label}
		style:width
		onkeydown={onKeydown}
		onclick={(e) => {
			if ((e.target as HTMLElement).closest('[role="menuitem"]')) onClose();
		}}
	>
		{@render children()}
	</div>
{/if}

<style>
	.menu {
		position: absolute;
		z-index: var(--z-menu);
		max-width: calc(100vw - 24px);
		max-height: calc(100dvh - 16px);
		overflow-y: auto;
		padding: 6px;
		border-radius: var(--r3);
		background: var(--elev1);
		border: 1px solid var(--line-soft);
		box-shadow: var(--shadow-lift);
		animation: pop 0.14s var(--ease);
	}
	.below {
		top: calc(100% + 8px);
	}
	.above {
		bottom: calc(100% + 8px);
	}
	.end {
		right: 0;
	}
	.start {
		left: 0;
	}
	.menu:popover-open {
		position: fixed;
		inset: auto;
		margin: 0;
		color: inherit;
	}
	@keyframes pop {
		from {
			opacity: 0;
			transform: translateY(-4px);
		}
	}
	.menu :global([role='menuitem']) {
		display: flex;
		align-items: center;
		gap: 12px;
		width: 100%;
		min-height: 44px;
		padding: 0 12px;
		border-radius: var(--r2);
		text-align: left;
		font-size: var(--fs-md);
		color: var(--text-hi);
	}
	.menu :global([role='menuitem']:hover),
	.menu :global([role='menuitem']:focus-visible) {
		background: var(--elev2);
		outline: none;
	}
	.menu :global([role='menuitem'].danger) {
		color: var(--err);
	}
	.menu :global([role='menuitem'] .hint) {
		margin-left: auto;
		color: var(--text-lo);
		font-size: var(--fs-xs);
	}
	.menu :global(hr) {
		border: 0;
		border-top: 1px solid var(--line-soft);
		margin: 6px 4px;
	}
	.menu :global(.menu-label) {
		padding: 8px 12px 4px;
		font-size: var(--fs-xs);
		color: var(--text-lo);
		font-weight: 600;
	}
</style>
