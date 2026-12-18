import { describe, expect, it } from 'vitest';
import { moveIndex } from './roving';

describe('moveIndex', () => {
	it.each<[string, number, number, string, number | null]>([
		['right moves on', 0, 3, 'ArrowRight', 1],
		['down moves on', 1, 3, 'ArrowDown', 2],
		['next wraps to the start', 2, 3, 'ArrowRight', 0],
		['left moves back', 2, 3, 'ArrowLeft', 1],
		['up moves back', 1, 3, 'ArrowUp', 0],
		['previous wraps to the end', 0, 3, 'ArrowLeft', 2],
		['Home goes first', 2, 3, 'Home', 0],
		['End goes last', 0, 3, 'End', 2],
		['nothing picked: next is the first', -1, 3, 'ArrowRight', 0],
		['nothing picked: previous is the last', -1, 3, 'ArrowUp', 2],
		['other keys do nothing', 1, 3, 'Enter', null],
		['an empty group does nothing', 0, 0, 'ArrowRight', null]
	])('%s', (_, i, n, key, want) => expect(moveIndex(i, n, key)).toBe(want));
});
