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
