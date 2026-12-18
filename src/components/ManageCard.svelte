<script lang="ts">
	import type { Snippet } from 'svelte';
	let {
		title,
		id,
		children
	}: { title: string; /** Anchor for ?find= links. */ id?: string; children: Snippet } = $props();
</script>

<section class="card" id={id ? `section-${id}` : undefined}>
	<h3>{title}</h3>
	{@render children()}
</section>

<style>
	.card {
		scroll-margin-top: calc(var(--topbar-h) + 16px);
		transition: box-shadow 0.4s;
		display: flex;
		flex-direction: column;
		gap: 12px;
		padding: 18px 20px;
		border-radius: var(--r3);
		background: var(--elev1);
		border: 1px solid var(--line-soft);
	}
	h3 {
		font-size: var(--fs-md);
	}
</style>
