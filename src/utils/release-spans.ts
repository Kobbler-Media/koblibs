export type ReleaseSpan = { text: string; state: 'matched' | 'unplaced' | 'plain' };

const SEP = /[\s._-]+/;
const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

/**
 * Marks the words of a release name that matched what was asked for and the ones nothing
 * explained. Terms match whole words, case-insensitively, with any of space . _ - between
 * their words, so "Spider Man" finds "Spider.Man". Longer terms win; matched beats unplaced.
 */
export function splitRelease(
	name: string,
	matched: string[],
	unplaced: string[] = []
): ReleaseSpan[] {
	if (!name) return [];
	const terms = [
		...matched.map((t) => ({ t, state: 'matched' as const })),
		...unplaced.map((t) => ({ t, state: 'unplaced' as const }))
	]
		.map(({ t, state }) => ({ words: t.trim().split(SEP).filter(Boolean), state }))
		.filter((x) => x.words.length > 0)
		.sort((a, b) => b.words.join(' ').length - a.words.join(' ').length);
	if (terms.length === 0) return [{ text: name, state: 'plain' }];

	const alt = terms.map((x) => `(${x.words.map(escape).join('[\\s._-]+')})`).join('|');
	const re = new RegExp(`(?<![\\p{L}\\p{N}])(?:${alt})(?![\\p{L}\\p{N}])`, 'giu');
	const out: ReleaseSpan[] = [];
	let at = 0;
	for (const m of name.matchAll(re)) {
		const i = m.index;
		if (i > at) out.push({ text: name.slice(at, i), state: 'plain' });
		const g = m.slice(1).findIndex((x) => x !== undefined);
		out.push({ text: m[0], state: terms[g].state });
		at = i + m[0].length;
	}
	if (at < name.length) out.push({ text: name.slice(at), state: 'plain' });
	return out;
}
