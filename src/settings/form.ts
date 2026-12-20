import type { FieldDef } from './catalog';

export type Draft = string | boolean;

/** Config value as the control shows it. */
export function toDraft(f: FieldDef, raw: unknown): Draft {
	if (f.kind === 'toggle') return raw === true;
	if (raw === null || raw === undefined) return '';
	if (f.kind === 'list') return Array.isArray(raw) ? raw.join(', ') : String(raw);
	if (f.kind === 'number' && typeof raw === 'number') {
		const v = f.scale ? raw / f.scale : raw;
		return String(Math.round(v * 1000) / 1000);
	}
	return String(raw);
}

export type Parsed = { ok: true; value: unknown } | { ok: false; error: string };

/** Control value back to what PATCH /config expects. `raw` is the stored value,
 *  which tells a numeric select apart from a string one. */
export function fromDraft(f: FieldDef, draft: Draft, raw: unknown): Parsed {
	if (f.kind === 'toggle') return { ok: true, value: draft === true };
	const text = String(draft).trim();
	if (f.kind === 'list') {
		return {
			ok: true,
			value: text
				? text
						.split(',')
						.map((s) => s.trim())
						.filter(Boolean)
				: []
		};
	}
	if (f.kind === 'number' || (f.kind === 'select' && typeof raw === 'number')) {
		if (!text) {
			if (f.clear_as !== undefined) return { ok: true, value: f.clear_as };
			return { ok: false, error: 'Enter a number.' };
		}
		const n = Number(text);
		if (!Number.isFinite(n)) return { ok: false, error: 'Enter a number.' };
		if (f.min !== undefined && n < f.min) return { ok: false, error: rangeMsg(f) };
		if (f.max !== undefined && n > f.max) return { ok: false, error: rangeMsg(f) };
		if (f.step === 1 && !Number.isInteger(n)) return { ok: false, error: 'Use a whole number.' };
		const v = f.scale ? Math.round(n * f.scale) : n;
		return { ok: true, value: v };
	}
	// String fields: the API treats "" as "clear"; null would mean "leave unchanged".
	return { ok: true, value: text };
}

function rangeMsg(f: FieldDef): string {
	const unit = f.unit ? ` ${f.unit}` : '';
	if (f.min !== undefined && f.max !== undefined)
		return `Use a value from ${f.min} to ${f.max}${unit}.`;
	if (f.min !== undefined) return `Use ${f.min}${unit} or more.`;
	return `Use ${f.max}${unit} or less.`;
}

export interface PatchResult {
	patch: Record<string, unknown>;
	errors: Record<string, string>;
}

/** Changed fields only, so saving one section never rewrites another's values. */
export function buildPatch(
	fields: FieldDef[],
	config: Record<string, unknown>,
	edits: Record<string, Draft>
): PatchResult {
	const patch: Record<string, unknown> = {};
	const errors: Record<string, string> = {};
	for (const f of fields) {
		if (!(f.key in edits)) continue;
		if (edits[f.key] === toDraft(f, config[f.key])) continue;
		const r = fromDraft(f, edits[f.key], config[f.key]);
		if (r.ok) patch[f.key] = r.value;
		else errors[f.key] = r.error;
	}
	return { patch, errors };
}

/** The API answers a bad PATCH with a plain message that names the key
 *  ("activity_limit must be > 0", "job_concurrency[scan] must be ..."). */
export function fieldForError<F extends FieldDef>(message: string, fields: F[]): F | undefined {
	return [...fields]
		.sort((a, b) => b.key.length - a.key.length)
		.find((f) => new RegExp(`\\b${f.key}\\b`).test(message));
}

/** Same message with keys swapped for labels, for the Basic view. */
export function humanizeError(message: string, fields: FieldDef[]): string {
	let out = message;
	for (const f of [...fields].sort((a, b) => b.key.length - a.key.length)) {
		out = out.replace(new RegExp(`\\b${f.key}\\b`, 'g'), f.label);
	}
	return out.charAt(0).toUpperCase() + out.slice(1);
}
