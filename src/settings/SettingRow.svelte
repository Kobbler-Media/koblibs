<script lang="ts">
	import type { Snippet } from 'svelte';
	import { advanced } from './advanced.svelte';

	let {
		label,
		help = '',
		field,
		error = '',
		forId,
		stack = false,
		inline = false,
		showKey = advanced.on,
		badge,
		children
	}: {
		label: string;
		help?: string;
		/** Config key: anchors ?find= links. */
		field?: string;
		/** Print the config key under the help; by default only in the Advanced view. */
		showKey?: boolean;
		error?: string;
		forId?: string;
		/** Put the control under the text (wide inputs, lists). */
		stack?: boolean;
		/** Keep the control beside the label on phones too (short controls). */
		inline?: boolean;
		/** Small marker after the label, such as "Needs a restart". */
		badge?: Snippet;
		children?: Snippet;
	} = $props();
</script>

<div class="row" class:stack class:inline data-field={field}>
	<div class="text">
		{#if forId}<label class="label" for={forId}>{label}</label>{:else}<span class="label">
				{label}
			</span>{/if}
		{@render badge?.()}
		{#if help}<p class="help">{help}</p>{/if}
		{#if field && showKey}<code class="key">{field}</code>{/if}
		{#if error}<p class="error" role="alert">{error}</p>{/if}
	</div>
	{#if children}<div class="control">{@render children()}</div>{/if}
</div>

<style>
	.row {
		display: flex;
		align-items: center;
		gap: 16px 24px;
		min-height: 48px;
		padding: 12px 0;
		border-top: 1px solid var(--line-soft);
		border-radius: var(--r1);
		transition: background 0.4s;
	}
	.row:first-child {
		border-top: 0;
	}
	.text {
		flex: 1;
		min-width: 0;
	}
	.label {
		font-weight: 600;
	}
	.help {
		color: var(--text-lo);
		font-size: var(--fs-sm);
		margin-top: 2px;
	}
	.key {
		display: inline-block;
		margin-top: 4px;
		font-size: var(--fs-xs);
		color: var(--text-xlo);
	}
	.error {
		color: var(--err);
		font-size: var(--fs-sm);
		margin-top: 4px;
	}
	.control {
		flex: none;
		display: flex;
		align-items: center;
		justify-content: flex-end;
		gap: 8px;
		max-width: min(360px, 55%);
	}
	.stack {
		flex-direction: column;
		align-items: stretch;
	}
	.stack .control {
		max-width: none;
		justify-content: flex-start;
		flex-wrap: wrap;
	}
	@media (max-width: 600px) {
		.row:not(.stack, .inline):has(:global(.input, .select)) {
			flex-direction: column;
			align-items: stretch;
		}
		.row:not(.stack, .inline):has(:global(.input, .select)) .control {
			max-width: none;
		}
		/* Two buttons beside the text would squeeze it to a word a line. */
		.row:not(.stack):has(.control > :global(.btn + .btn)) {
			flex-direction: column;
			align-items: stretch;
		}
		.row:not(.stack):has(.control > :global(.btn + .btn)) .control {
			max-width: none;
			justify-content: flex-start;
		}
	}
</style>
