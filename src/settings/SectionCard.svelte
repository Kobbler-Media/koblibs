<script lang="ts">
	import type { Snippet } from 'svelte';
	import { advanced } from './advanced.svelte';

	let {
		id,
		title,
		help = '',
		advancedOnly = false,
		actions,
		footer,
		showFooter = true,
		children
	}: {
		/** Anchors ?find= links: the card is #section-{id}. */
		id: string;
		title: string;
		help?: string;
		/** The whole section only shows in the Advanced view. */
		advancedOnly?: boolean;
		actions?: Snippet;
		footer?: Snippet;
		showFooter?: boolean;
		children: Snippet;
	} = $props();
</script>

{#if advanced.on || !advancedOnly}
	<section class="card" id="section-{id}" aria-labelledby="h-{id}">
		<header>
			<div>
				<h2 id="h-{id}">{title}</h2>
				{#if help}<p class="help">{help}</p>{/if}
			</div>
			{#if actions}<div class="actions">{@render actions()}</div>{/if}
		</header>
		<div class="body">{@render children()}</div>
		{#if footer && showFooter}<footer>{@render footer()}</footer>{/if}
	</section>
{/if}

<style>
	.card {
		padding: 20px clamp(16px, 2vw, 24px);
		border-radius: var(--r3);
		background: var(--elev1);
		border: 1px solid var(--line-soft);
		scroll-margin-top: calc(var(--topbar-h) + 16px);
		transition: box-shadow 0.4s;
	}
	header {
		display: flex;
		align-items: flex-start;
		justify-content: space-between;
		gap: 12px;
		flex-wrap: wrap;
		margin-bottom: 8px;
	}
	h2 {
		font-size: var(--fs-lg);
	}
	.help {
		color: var(--text-lo);
		font-size: var(--fs-sm);
		margin-top: 4px;
	}
	.actions {
		display: flex;
		gap: 8px;
		flex-wrap: wrap;
	}
	footer {
		display: flex;
		justify-content: flex-end;
		align-items: center;
		gap: 8px;
		flex-wrap: wrap;
		margin-top: 12px;
		padding-top: 12px;
		border-top: 1px solid var(--line-soft);
	}
</style>
