<script lang="ts">
	import type { Snippet } from 'svelte';
	let { label, children }: { label?: string; children: Snippet } = $props();
</script>

<ol class="story" aria-label={label}>{@render children()}</ol>

<style>
	.story {
		list-style: none;
		margin: 0;
		padding: 0;
	}
</style>
