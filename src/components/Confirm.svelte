<script lang="ts">
	import Modal from './Modal.svelte';
	import { errorText } from '../utils/error-text';

	let {
		title,
		message,
		confirmLabel = 'Delete',
		cancelLabel = 'Cancel',
		danger = true,
		onConfirm,
		onCancel
	}: {
		title: string;
		message: string;
		confirmLabel?: string;
		cancelLabel?: string;
		danger?: boolean;
		onConfirm: () => Promise<void> | void;
		onCancel: () => void;
	} = $props();

	let busy = $state(false);
	let error = $state('');

	async function confirm() {
		busy = true;
		error = '';
		try {
			await onConfirm();
		} catch (e) {
			error = errorText(e, 'That did not work.');
		} finally {
			busy = false;
		}
	}
</script>

<Modal {title} onClose={onCancel} width="440px">
	<p class="msg">{message}</p>
	{#if error}<p class="err" role="alert">{error}</p>{/if}
	{#snippet footer()}
		<button class="btn btn-quiet" onclick={onCancel} disabled={busy}>{cancelLabel}</button>
		<button class="btn {danger ? 'btn-danger' : 'btn-primary'}" onclick={confirm} disabled={busy}>
			{busy ? 'Working…' : confirmLabel}
		</button>
	{/snippet}
</Modal>

<style>
	.msg {
		color: var(--text-md);
		line-height: 1.55;
	}
	.err {
		color: var(--err);
		margin-top: 12px;
	}
</style>
