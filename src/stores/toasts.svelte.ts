export interface ToastItem {
	id: number;
	message: string;
	kind: 'info' | 'error';
	action?: { label: string; run: () => void };
}

class Toasts {
	items = $state<ToastItem[]>([]);
	#next = 1;

	show(message: string, opts: { kind?: 'info' | 'error'; action?: ToastItem['action']; ms?: number } = {}) {
		const id = this.#next++;
		this.items = [...this.items, { id, message, kind: opts.kind ?? 'info', action: opts.action }];
		setTimeout(() => this.dismiss(id), opts.ms ?? (opts.kind === 'error' ? 7000 : 3500));
	}

	error(message: string, err?: unknown) {
		const detail = err instanceof Error && err.message ? `: ${err.message}` : '';
		this.show(message + detail, { kind: 'error' });
	}

	dismiss(id: number) {
		this.items = this.items.filter((t) => t.id !== id);
	}
}

export const toasts = new Toasts();
