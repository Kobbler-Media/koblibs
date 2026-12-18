<script lang="ts">
	import type { Snippet } from 'svelte';

	/** A finished or empty list: one headline, one line of what happens next, an optional action. */
	let { title, detail, children }: { title: string; detail?: string; children?: Snippet } =
		$props();
</script>

<div class="empty" role="status">
	<strong>{title}</strong>
	{#if detail}<span>{detail}</span>{/if}
	{#if children}<div class="act">{@render children()}</div>{/if}
</div>

<style>
	.empty {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 8px;
		padding: 64px 24px;
		text-align: center;
		border-radius: var(--r4);
		background: var(--elev1);
	}
	strong {
		font-family: var(--font-display);
		font-size: var(--fs-xl);
	}
	span {
		color: var(--text-lo);
	}
	.act {
		margin-top: 8px;
	}
</style>
