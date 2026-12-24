import { describe, expect, it } from 'vitest';
import { inUse, type GroupDef } from './catalog';

const field = (key: string, needs?: string[]) => ({
	key,
	label: key,
	help: '',
	kind: 'text' as const,
	needs
});
const section = (id: string, needs?: string[], fields = [field('a'), field('b', ['tv'])]) => ({
	id,
	title: id,
	help: '',
	needs,
	fields
});
const group = (id: string, sections: ReturnType<typeof section>[], needs?: string[]): GroupDef => ({
	id,
	label: id,
	help: '',
	path: `/${id}`,
	admin_only: true,
	needs,
	sections
});

const groups = [
	group('plain', [section('always'), section('books', ['books'])]),
	group('reading', [section('any')], ['books', 'audiobooks']),
	group('empties', [section('books', ['books'])])
];

const outline = (on: string[]) =>
	inUse(groups, new Set(on)).map((g) => [
		g.id,
		...g.sections.map((s) => `${s.id}:${s.fields?.map((f) => f.key).join('')}`)
	]);

describe('inUse', () => {
	it.each([
		[
			['tv', 'books'],
			[
				['plain', 'always:ab', 'books:ab'],
				['reading', 'any:ab'],
				['empties', 'books:ab']
			]
		],
		[
			['audiobooks'],
			[
				['plain', 'always:a'],
				['reading', 'any:a']
			]
		],
		[[], [['plain', 'always:a']]]
	])('with %j on', (on, expected) => {
		expect(outline(on)).toEqual(expected);
	});
});
