/** Long-press on touch: calls `onPress` after a held, still finger and swallows the click
 *  that follows, wherever it lands: the row's own link, or a bar that opened under the finger. */
export function longpress(node: HTMLElement, onPress: () => void) {
	const HOLD_MS = 450;
	const SLOP_PX = 10;
	let timer: ReturnType<typeof setTimeout> | undefined;
	let start: { x: number; y: number } | null = null;
	let fired = false;
	const CAPTURE = { capture: true };

	const cancel = () => {
		clearTimeout(timer);
		start = null;
	};
	const swallow = (e: Event) => {
		release();
		e.preventDefault();
		e.stopPropagation();
	};
	const release = () => {
		fired = false;
		window.removeEventListener('click', swallow, CAPTURE);
		window.removeEventListener('pointerdown', release, CAPTURE);
	};
	const down = (e: PointerEvent) => {
		if (e.pointerType !== 'touch') return;
		start = { x: e.clientX, y: e.clientY };
		timer = setTimeout(() => {
			fired = true;
			start = null;
			window.addEventListener('click', swallow, CAPTURE);
			window.addEventListener('pointerdown', release, CAPTURE);
			onPress();
		}, HOLD_MS);
	};
	const move = (e: PointerEvent) => {
		if (start && Math.hypot(e.clientX - start.x, e.clientY - start.y) > SLOP_PX) cancel();
	};
	const menu = (e: Event) => {
		if (fired || start) e.preventDefault();
	};

	node.addEventListener('pointerdown', down);
	node.addEventListener('pointermove', move);
	node.addEventListener('pointerup', cancel);
	node.addEventListener('pointercancel', cancel);
	node.addEventListener('contextmenu', menu);
	return {
		update(next: () => void) {
			onPress = next;
		},
		destroy() {
			cancel();
			node.removeEventListener('pointerdown', down);
			node.removeEventListener('pointermove', move);
			node.removeEventListener('pointerup', cancel);
			node.removeEventListener('pointercancel', cancel);
			node.removeEventListener('contextmenu', menu);
		}
	};
}
