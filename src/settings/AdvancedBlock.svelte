<script lang="ts">
	import type { Snippet } from 'svelte';
	import { advanced } from './advanced.svelte';

	let {
		title = 'Advanced',
		force = false,
		children
	}: {
		title?: string;
		/** Show it even while the Advanced switch is off (a section that is only expert settings). */
		force?: boolean;
		children: Snippet;
	} = $props();

	const id = $props.id();
</script>

{#if force || advanced.on}
	<section class="adv" aria-labelledby="adv-{id}">
		<h3 class="adv-h" id="adv-{id}">
			<svg
				viewBox="0 0 24 24"
				width="16"
				height="16"
				fill="none"
				stroke="currentColor"
				stroke-width="1.8"
				stroke-linecap="round"
				stroke-linejoin="round"
				aria-hidden="true"
			>
				<path d="M4 21v-7M4 10V3M12 21v-9M12 8V3M20 21v-5M20 12V3M1 14h6M9 8h6M17 16h6" />
			</svg>{title}
		</h3>
		{@render children()}
	</section>
{/if}

<style>
	.adv {
		display: flex;
		flex-direction: column;
		gap: 16px;
		padding: 16px;
		border: 1px dashed color-mix(in srgb, var(--action) 45%, var(--line));
		border-radius: var(--r3);
		background: color-mix(in srgb, var(--action) 4%, transparent);
		min-width: 0;
	}
	.adv-h {
		display: flex;
		align-items: center;
		gap: 8px;
		margin: 0;
		font-family: var(--font);
		font-size: var(--fs-xs);
		font-weight: 700;
		letter-spacing: 0.08em;
		text-transform: uppercase;
		color: var(--action);
	}
</style>
