<script lang="ts">
	import Confirm from '../components/Confirm.svelte';
	import { toasts } from '../stores/toasts.svelte';
	import { errorText } from '../utils/error-text';
	import SettingRow from './SettingRow.svelte';

	let {
		label,
		help = '',
		button,
		run,
		confirm,
		danger = false,
		disabled = false
	}: {
		label: string;
		help?: string;
		button: string;
		/** Resolves to the line shown under the row once the server answers. */
		run: () => Promise<string | void>;
		confirm?: { title: string; message: string; confirmLabel?: string };
		danger?: boolean;
		disabled?: boolean;
	} = $props();

	let busy = $state(false);
	let result = $state('');
	let error = $state('');
	let asking = $state(false);

	async function go() {
		busy = true;
		result = '';
		error = '';
		try {
			result = (await run()) || 'Done.';
		} catch (e) {
			error = errorText(e, 'That did not work.');
			toasts.error(`${label} failed`, e);
		} finally {
			busy = false;
		}
	}
</script>

<SettingRow {label} {help} {error}>
	<button
		class={['btn btn-quiet btn-sm', { 'danger-text': danger }]}
		disabled={busy || disabled}
		onclick={() => (confirm ? (asking = true) : go())}
	>
		{busy ? 'Working…' : button}
	</button>
</SettingRow>
{#if result}<p class="result" role="status">{result}</p>{/if}

{#if asking && confirm}
	<Confirm
		title={confirm.title}
		message={confirm.message}
		confirmLabel={confirm.confirmLabel ?? button}
		{danger}
		onCancel={() => (asking = false)}
		onConfirm={async () => {
			asking = false;
			await go();
		}}
	/>
{/if}

<style>
	.result {
		margin: -4px 0 8px;
		color: var(--ok);
		font-size: var(--fs-sm);
	}
	.danger-text {
		color: var(--err);
	}
</style>
