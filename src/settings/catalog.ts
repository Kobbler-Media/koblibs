/** Parts of the app an entry is about: it shows when any of them is on, or always without this. */
export type Needs = string[];

export type FieldKind = 'text' | 'secret' | 'number' | 'toggle' | 'select' | 'list';

export interface FieldDef<K extends string = string> {
	key: K;
	label: string;
	help: string;
	kind: FieldKind;
	/** Left out of the short view of its section. */
	advanced?: boolean;
	options?: { value: string; label: string }[];
	min?: number;
	max?: number;
	step?: number;
	/** Shown value is raw / scale (bytes as GB, seconds as days). */
	scale?: number;
	unit?: string;
	/** Shown in an empty box; for a select, what having no value means. */
	placeholder?: string;
	/** Number sent when the box is left empty; without it an empty number is an error. */
	clear_as?: number;
	/** The server only reads it when it starts. */
	restart?: boolean;
	/** Hidden unless another field in the section holds this value. */
	show_if?: { key: K; is: unknown };
	aliases?: string[];
	needs?: Needs;
}

export interface SectionDef<K extends string = string> {
	id: string;
	title: string;
	help: string;
	aliases?: string[];
	/** The whole section only shows in the Advanced view. */
	advanced?: boolean;
	needs?: Needs;
	fields?: FieldDef<K>[];
}

export interface GroupDef<K extends string = string> {
	id: string;
	label: string;
	help: string;
	path: string;
	admin_only: boolean;
	aliases?: string[];
	needs?: Needs;
	sections: SectionDef<K>[];
}

/** The groups left when only `on` parts of the app are in use; one with no sections left goes too. */
export function inUse<K extends string>(
	groups: GroupDef<K>[],
	on: ReadonlySet<string>
): GroupDef<K>[] {
	const kept = (entry: { needs?: Needs }) =>
		!entry.needs || entry.needs.some((part) => on.has(part));
	return groups
		.filter(kept)
		.map((g) => ({
			...g,
			sections: g.sections
				.filter(kept)
				.map((s) => (s.fields ? { ...s, fields: s.fields.filter(kept) } : s))
		}))
		.filter((g) => g.sections.length > 0);
}

export function isShown(f: FieldDef, values: Record<string, unknown>): boolean {
	return !f.show_if || values[f.show_if.key] === f.show_if.is;
}
