import { describe, expect, it } from 'vitest';
import { render } from 'svelte/server';
import { addTags, removeTag, toggleValue } from './tags';
import TagInput from '../components/TagInput.svelte';
import ChipSelect from '../components/ChipSelect.svelte';

describe('addTags', () => {
	it.each<[string, string[], string, string[]]>([
		['adds a trimmed entry', ['a'], '  b ', ['a', 'b']],
		['splits commas and lines', [], 'x, y\nz', ['x', 'y', 'z']],
		['skips blanks', ['a'], ' , ,', ['a']],
		['skips what is there, ignoring case', ['Dubbed'], 'dubbed, sample', ['Dubbed', 'sample']],
		['skips repeats within the input', [], 'cam, CAM', ['cam']]
	])('%s', (_, tags, raw, want) => expect(addTags(tags, raw)).toEqual(want));

	it('leaves the input array alone', () => {
		const tags = ['a'];
		addTags(tags, 'b');
		expect(tags).toEqual(['a']);
	});
});

describe('removeTag', () => {
	it('removes by position', () => expect(removeTag(['a', 'b', 'c'], 1)).toEqual(['a', 'c']));
	it('out of range is a no-op', () => expect(removeTag(['a'], 5)).toEqual(['a']));
});

describe('toggleValue', () => {
	it('adds what is missing', () => expect(toggleValue(['tv'], 'movies')).toEqual(['tv', 'movies']));
	it('removes what is there', () =>
		expect(toggleValue(['tv', 'movies'], 'tv')).toEqual(['movies']));
});

describe('TagInput', () => {
	it('lists each tag with a named remove button and an input', () => {
		const h = render(TagInput, {
			props: { tags: ['dubbed', 'sample'], label: 'Words that rule a release out' }
		}).body;
		expect(h).toContain('aria-label="Remove dubbed"');
		expect(h).toContain('aria-label="Remove sample"');
		expect(h).toMatch(/<input[^>]*aria-label="Words that rule a release out"/);
	});
});

describe('ChipSelect', () => {
	it('presses the picked options only', () => {
		const h = render(ChipSelect, {
			props: {
				options: [
					{ value: 'tv', label: 'TV' },
					{ value: 'music', label: 'Music' }
				],
				value: ['tv'],
				label: 'Use it for'
			}
		}).body;
		expect(h).toMatch(/aria-pressed="true"[^>]*>TV</);
		expect(h).toMatch(/aria-pressed="false"[^>]*>Music</);
	});
});
