import { toasts } from '../stores/toasts.svelte';

export async function copyText(text: string, done: string): Promise<boolean> {
	try {
		await navigator.clipboard.writeText(text);
		toasts.show(done);
		return true;
	} catch (e) {
		toasts.error('Could not copy to the clipboard', e);
		return false;
	}
}
