export const ALPHABET = [...'#ABCDEFGHIJKLMNOPQRSTUVWXYZ'];

export interface LetterKey {
	letter: string;
	label: string;
	enabled: boolean;
}

/** Keys for the A to Z bar. No known letters means the lookup failed or hasn't run, so every key stays usable. */
export function letterKeys(have: readonly string[]): LetterKey[] {
	const known = new Set(have.map((l) => (/^[A-Z]$/i.test(l) ? l.toUpperCase() : '#')));
	return ALPHABET.map((letter) => ({
		letter,
		label: letter === '#' ? 'Numbers and symbols' : letter,
		enabled: known.size === 0 || known.has(letter)
	}));
}

/** The letter a title files under, from the key the server sorts by: leading articles don't count. */
export function letterOf(title: string, sortTitle?: string | null): string {
	const key = sortTitle || title.trim().replace(/^(the|an|a)\s+(?=\S)/i, '');
	const first = key.charAt(0).toUpperCase();
	return /^[A-Z]$/.test(first) ? first : '#';
}

const MIN_LETTER_PX = 13;

/** What each of `n` keys draws in a strip this tall: its letter, a dot, or nothing. Short strips
 *  show every second, third... letter with a dot between. */
export function letterMarks(n: number, height: number): ('letter' | 'dot' | 'none')[] {
	const step = Math.max(1, Math.ceil((MIN_LETTER_PX * n) / Math.max(1, height)));
	return Array.from({ length: n }, (_, i) =>
		i % step === 0 ? 'letter' : step > 1 && i % step === Math.floor(step / 2) ? 'dot' : 'none'
	);
}

/** The key under a pointer `y` pixels down the strip, or the nearest one that has titles. */
export function letterAt(y: number, height: number, keys: readonly LetterKey[]): string | null {
	const i = Math.min(keys.length - 1, Math.max(0, Math.floor((y / height) * keys.length)));
	for (let d = 0; d < keys.length; d++) {
		const near = [keys[i + d], keys[i - d]].find((k) => k?.enabled);
		if (near) return near.letter;
	}
	return null;
}
