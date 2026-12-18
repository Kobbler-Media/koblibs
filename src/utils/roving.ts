/** Where an arrow, Home or End key moves selection in a radio group of n items; null for other keys. */
export function moveIndex(current: number, n: number, key: string): number | null {
	if (n === 0) return null;
	switch (key) {
		case 'ArrowRight':
		case 'ArrowDown':
			return current < 0 ? 0 : (current + 1) % n;
		case 'ArrowLeft':
		case 'ArrowUp':
			return current < 0 ? n - 1 : (current - 1 + n) % n;
		case 'Home':
			return 0;
		case 'End':
			return n - 1;
		default:
			return null;
	}
}
