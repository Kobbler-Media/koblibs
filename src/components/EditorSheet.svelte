<script lang="ts">
	import type { Snippet } from 'svelte';
	import Confirm from './Confirm.svelte';
	import Modal from './Modal.svelte';
	import { errorText } from '../utils/error-text';

	let {
		title,
		subtitle,
		headerAside,
		footerStart,
		bottomSheet = false,
		submitLabel = 'Save',
		busyLabel = 'Saving…',
		onSubmit,
		onClose,
		children,
		art,
		hint,
		width = '640px'
	}: {
		title: string;
		subtitle?: string;
		/** Beside the title, e.g. the Advanced switch. */
		headerAside?: Snippet;
		/** Left end of the footer, e.g. a destructive Remove behind Confirm. */
		footerStart?: Snippet;
		/** A bottom sheet on phones instead of a full-screen page. */
		bottomSheet?: boolean;
		submitLabel?: string;
		busyLabel?: string;
		/** Throw to keep the sheet open with the error shown. */
		onSubmit: () => Promise<void>;
		onClose: () => void;
		children: Snippet;
		/** Artwork beside the fields on wide screens, above them on narrow ones. */
		art?: Snippet;
		hint?: string;
		width?: string;
	} = $props();

	const id = $props.id();
	let busy = $state(false);
	let error = $state('');
	let edited = false;
	let discarding = $state(false);

	// Cancel is a decision; a stray tap on the backdrop, Escape or Back is not.
	function canClose(): boolean {
		if (edited) discarding = true;
		return !edited;
	}

	async function submit(e: SubmitEvent) {
		e.preventDefault();
		busy = true;
		error = '';
		try {
			await onSubmit();
		} catch (err) {
			error = errorText(err, 'That did not work.');
		} finally {
			busy = false;
		}
	}
</script>

<Modal
	{title}
	{subtitle}
	{headerAside}
	{onClose}
	width={art ? `max(${width}, 760px)` : width}
	sheet
	{bottomSheet}
	{canClose}
>
	<form
		id="sheet-{id}"
		class={['sheet', { 'with-art': !!art }]}
		onsubmit={submit}
		oninput={() => (edited = true)}
	>
		{#if art}<div class="art">{@render art()}</div>{/if}
		<div class="fields">
			{@render children()}
			{#if hint}<p class="muted hint">{hint}</p>{/if}
			{#if error}<p class="err" role="alert">{error}</p>{/if}
		</div>
	</form>
	{#snippet footer()}
		{#if footerStart}<span class="start">{@render footerStart()}</span>{/if}
		<button type="button" class="btn btn-quiet" onclick={onClose} disabled={busy}>Cancel</button>
		<button type="submit" form="sheet-{id}" class="btn btn-primary" disabled={busy}>
			{busy ? busyLabel : submitLabel}
		</button>
	{/snippet}
</Modal>

{#if discarding}
	<Confirm
		title="Discard your changes?"
		message="What you changed here isn't saved yet."
		confirmLabel="Discard"
		cancelLabel="Keep editing"
		onConfirm={onClose}
		onCancel={() => (discarding = false)}
	/>
{/if}

<style>
	.start {
		display: flex;
		gap: 8px;
		margin-right: auto;
	}
	.sheet.with-art {
		display: grid;
		grid-template-columns: minmax(160px, 220px) 1fr;
		gap: 24px;
		align-items: start;
	}
	.art {
		display: flex;
		flex-direction: column;
		gap: 16px;
	}
	.fields {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(min(100%, 200px), 1fr));
		gap: 14px 16px;
		min-width: 0;
	}
	.fields :global(label) {
		display: flex;
		flex-direction: column;
		gap: 6px;
		font-size: var(--fs-sm);
		color: var(--text-lo);
		min-width: 0;
	}
	.fields :global(label > .input),
	.fields :global(label > .select) {
		color: var(--text-hi);
		font-size: var(--fs-md);
	}
	.fields :global(.wide) {
		grid-column: 1 / -1;
	}
	.fields :global(label.check) {
		flex-direction: row;
		align-items: center;
		gap: 10px;
		min-height: var(--hit);
		color: var(--text-hi);
	}
	.hint,
	.err {
		grid-column: 1 / -1;
		margin: 0;
		font-size: var(--fs-sm);
	}
	.err {
		color: var(--err);
	}
	@media (max-width: 640px) {
		.sheet.with-art {
			grid-template-columns: 1fr;
		}
		.art {
			flex-direction: row;
			align-items: flex-end;
		}
		.art > :global(*) {
			flex: 1 1 0;
			min-width: 0;
			max-width: 150px;
		}
	}
</style>
