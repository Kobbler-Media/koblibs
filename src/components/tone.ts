export type Tone = 'ok' | 'warn' | 'want' | 'busy' | 'bad' | 'quiet';

const COLOR: Record<Tone, string> = {
	ok: 'var(--ok)',
	warn: 'var(--warn)',
	want: 'var(--acc-wanted)',
	busy: 'var(--acc-down)',
	bad: 'var(--err)',
	quiet: 'var(--text-lo)'
};

export const toneColor = (t: Tone): string => COLOR[t];

export type Accent =
	| 'home'
	| 'movies'
	| 'tv'
	| 'sports'
	| 'books'
	| 'audio'
	| 'live'
	| 'iptv'
	| 'wanted'
	| 'down'
	| 'notif'
	| 'cal'
	| 'set';
