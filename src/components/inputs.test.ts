import { describe, expect, it } from 'vitest';
import { render } from 'svelte/server';
import SecretInput from './SecretInput.svelte';
import FieldControl from '../settings/FieldControl.svelte';

describe('SecretInput', () => {
	it('hides the value with a Show button', () => {
		const h = render(SecretInput, { props: { value: 'abc', label: 'Token' } }).body;
		expect(h).toContain('type="password"');
		expect(h).toContain('aria-label="Token"');
		expect(h).toContain('aria-label="Show"');
	});
});

describe('FieldControl', () => {
	it('draws a secret field as a SecretInput', () => {
		const h = render(FieldControl, {
			props: {
				field: { key: 'k', label: 'Key', help: '', kind: 'secret' },
				value: 'x',
				id: 'f',
				onchange() {}
			}
		}).body;
		expect(h).toContain('type="password"');
		expect(h).toContain('aria-label="Show"');
	});
	it('draws a text field as plain text', () => {
		const h = render(FieldControl, {
			props: {
				field: { key: 'k', label: 'Name', help: '', kind: 'text' },
				value: 'x',
				id: 'f',
				onchange() {}
			}
		}).body;
		expect(h).toContain('type="text"');
		expect(h).not.toContain('aria-label="Show"');
	});
});
