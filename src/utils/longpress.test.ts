import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { longpress } from './longpress';

function pointer(type: string, pointerType = 'touch') {
	return Object.assign(new Event(type, { cancelable: true }), {
		pointerType,
		clientX: 5,
		clientY: 5
	});
}

describe('longpress', () => {
	let win: EventTarget;
	let node: EventTarget;
	let pressed: number;

	beforeEach(() => {
		vi.useFakeTimers();
		win = new EventTarget();
		node = new EventTarget();
		pressed = 0;
		vi.stubGlobal('window', win);
		longpress(node as HTMLElement, () => pressed++);
	});
	afterEach(() => {
		vi.useRealTimers();
		vi.unstubAllGlobals();
	});

	const clickReaches = () => {
		const e = new Event('click', { cancelable: true });
		win.dispatchEvent(e);
		return !e.defaultPrevented;
	};

	it('swallows the click that ends the hold, wherever it lands', () => {
		node.dispatchEvent(pointer('pointerdown'));
		vi.advanceTimersByTime(500);
		expect(pressed).toBe(1);
		expect(clickReaches()).toBe(false);
		expect(clickReaches()).toBe(true);
	});

	it('lets the next tap through when the hold ended without a click', () => {
		node.dispatchEvent(pointer('pointerdown'));
		vi.advanceTimersByTime(500);
		win.dispatchEvent(pointer('pointerdown'));
		expect(clickReaches()).toBe(true);
	});

	it.each([
		['a quick tap', 'touch', 100],
		['a mouse', 'mouse', 900]
	])('ignores %s', (_, type, ms) => {
		node.dispatchEvent(pointer('pointerdown', type));
		vi.advanceTimersByTime(ms);
		node.dispatchEvent(pointer('pointerup', type));
		vi.advanceTimersByTime(900);
		expect(pressed).toBe(0);
		expect(clickReaches()).toBe(true);
	});
});
