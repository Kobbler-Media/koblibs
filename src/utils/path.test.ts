import { describe, expect, it } from 'vitest';
import { folderName, pathCrumbs } from './path';

describe('pathCrumbs', () => {
	it.each<[string, string[]]>([
		['/', ['/']],
		['', ['/']],
		['/media', ['/', '/media']],
		['/media/tv/', ['/', '/media', '/media/tv']],
		['//srv//books', ['/', '/srv', '/srv/books']]
	])('%s', (path, want) => expect(pathCrumbs(path).map((c) => c.path)).toEqual(want));

	it('names each crumb after its folder', () =>
		expect(pathCrumbs('/srv/books').map((c) => c.name)).toEqual(['/', 'srv', 'books']));
});

describe('folderName', () => {
	it.each<[string, string]>([
		['/srv/books', 'books'],
		['/srv/books/', 'books'],
		['/', '']
	])('%s = %s', (path, want) => expect(folderName(path)).toBe(want));
});
