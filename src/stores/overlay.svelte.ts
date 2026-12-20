import { untrack } from 'svelte';

export type OverlayEntry = { id: string; closeFn: () => void; lock: boolean };
let overlayStack = $state<OverlayEntry[]>([]);

// One global Escape listener and one scroll lock for the whole stack: the listener while
// anything is open, the lock while something that covers the page is (a menu doesn't).
// Per-overlay listeners would fire N times per keypress.
let teardown: (() => void) | null = null;
let unlock: (() => void) | null = null;

function onKeydown(e: KeyboardEvent) {
	if (e.key === 'Escape') closeTopOverlay();
}

function activate() {
	if (teardown || typeof document === 'undefined') return;
	// Bubble phase on window, so a component that owns Escape for its own popup
	// (SearchSelect's dropdown) can claim it first from a capture-phase listener.
	window.addEventListener('keydown', onKeydown);
	teardown = () => window.removeEventListener('keydown', onKeydown);
}

function syncLock() {
	if (typeof document === 'undefined') return;
	const wanted = untrack(() => overlayStack).some((e) => e.lock);
	if (wanted && !unlock) {
		const previousOverflow = document.body.style.overflow;
		document.body.style.overflow = 'hidden';
		unlock = () => (document.body.style.overflow = previousOverflow);
	} else if (!wanted) {
		unlock?.();
		unlock = null;
	}
}

function deactivate() {
	teardown?.();
	teardown = null;
}

export function registerOverlay(id: string, closeFn: () => void, { lock = true } = {}) {
	const current = untrack(() => overlayStack);
	overlayStack = [...current.filter((e: OverlayEntry) => e.id !== id), { id, closeFn, lock }];
	activate();
	syncLock();
}

export function unregisterOverlay(id: string) {
	const current = untrack(() => overlayStack);
	overlayStack = current.filter((e: OverlayEntry) => e.id !== id);
	if (overlayStack.length === 0) deactivate();
	syncLock();
}

export function closeTopOverlay(): boolean {
	if (overlayStack.length === 0) return false;
	const top = overlayStack[overlayStack.length - 1];
	overlayStack = overlayStack.slice(0, -1);
	if (overlayStack.length === 0) deactivate();
	syncLock();
	top.closeFn();
	return true;
}

export function hasOpenOverlays(): boolean {
	return overlayStack.length > 0;
}
