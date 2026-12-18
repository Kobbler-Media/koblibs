import type { Tone } from '../components/tone';

export function usageFraction(used: number, max: number): number {
	if (!Number.isFinite(used) || !Number.isFinite(max) || max <= 0) return 0;
	return Math.min(1, Math.max(0, used / max));
}

/** Teal while there is room, amber past 90% (where background work slows down), red when spent. */
export function usageTone(fraction: number): Tone {
	if (fraction >= 1) return 'bad';
	if (fraction >= 0.9) return 'warn';
	return 'busy';
}
