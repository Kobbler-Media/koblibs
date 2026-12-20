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
}

export interface SectionDef<K extends string = string> {
	id: string;
	title: string;
	help: string;
	aliases?: string[];
	/** The whole section only shows in the Advanced view. */
	advanced?: boolean;
	fields?: FieldDef<K>[];
}

export interface GroupDef<K extends string = string> {
	id: string;
	label: string;
	help: string;
	path: string;
	admin_only: boolean;
	aliases?: string[];
	sections: SectionDef<K>[];
}

export function isShown(f: FieldDef, values: Record<string, unknown>): boolean {
	return !f.show_if || values[f.show_if.key] === f.show_if.is;
}
