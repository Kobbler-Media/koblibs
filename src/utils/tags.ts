/** Adds comma- or line-separated entries, trimmed, skipping any already there (case-insensitive). */
export function addTags(tags: string[], raw: string): string[] {
	const seen = new Set(tags.map((t) => t.toLowerCase()));
	const out = [...tags];
	for (const part of raw.split(/[,\n]/)) {
		const t = part.trim();
		if (!t || seen.has(t.toLowerCase())) continue;
		seen.add(t.toLowerCase());
		out.push(t);
	}
	return out;
}

export const removeTag = (tags: string[], i: number): string[] => tags.filter((_, j) => j !== i);

export const toggleValue = <T>(list: T[], v: T): T[] =>
	list.includes(v) ? list.filter((x) => x !== v) : [...list, v];
