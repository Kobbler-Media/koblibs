import type { Tone } from '../components/tone';

export const clampScore = (v: number): number =>
	Number.isFinite(v) ? Math.round(Math.min(100, Math.max(0, v))) : 0;

export function scoreTone(v: number): Tone {
	const s = clampScore(v);
	return s >= 80 ? 'ok' : s >= 50 ? 'warn' : 'bad';
}
