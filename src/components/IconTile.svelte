<script lang="ts">
	import type { Snippet } from 'svelte';
	import { toneColor, type Accent, type Tone } from './tone';

	let {
		accent,
		tone = 'quiet',
		size = 'md',
		label,
		children
	}: {
		/** An area accent (movies, tv, sports, books, ...); wins over tone. */
		accent?: Accent;
		tone?: Tone;
		/** 32, 44 (40 on phones) or 56 px. */
		size?: 'sm' | 'md' | 'lg';
		/** Spoken name, e.g. "Movie"; decorative without one. */
		label?: string;
		/** A line icon; it is sized to the tile. */
		children: Snippet;
	} = $props();

	const color = $derived(accent ? `var(--acc-${accent})` : toneColor(tone));
</script>

<span
	class="tile {size}"
	style:--tile-color={color}
	role={label ? 'img' : undefined}
	aria-label={label}
	aria-hidden={label ? undefined : 'true'}
>
	{@render children()}
</span>

<style>
	.tile {
		display: grid;
		place-items: center;
		flex: none;
		color: var(--tile-color);
		background: color-mix(in srgb, var(--tile-color) 18%, transparent);
	}
	.tile :global(svg) {
		width: 45%;
		height: 45%;
	}
	.sm {
		width: 32px;
		height: 32px;
		border-radius: var(--r1);
	}
	.md {
		width: 44px;
		height: 44px;
		border-radius: var(--r2);
	}
	.lg {
		width: 56px;
		height: 56px;
		border-radius: var(--r3);
	}
	@media (max-width: 719.98px) {
		.md {
			width: 40px;
			height: 40px;
		}
	}
</style>
