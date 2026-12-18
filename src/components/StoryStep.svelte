<script lang="ts">
	import type { Snippet } from 'svelte';
	import { toneColor, type Tone } from './tone';

	let {
		title,
		time,
		tone = 'ok',
		icon,
		children
	}: {
		title: string;
		/** Already formatted, e.g. "20:22". Moves into the title line on phones. */
		time?: string;
		tone?: Tone;
		/** A line icon about 15px; a dot when absent. */
		icon?: Snippet;
		/** Sentences, chips, a chart, links. */
		children?: Snippet;
	} = $props();
</script>

<li class="step" style:--step-color={toneColor(tone)}>
	<span class="time" aria-hidden="true">{time ?? ''}</span>
	<span class="rail" aria-hidden="true">
		<span class="node">
			{#if icon}{@render icon()}{:else}<span class="dot"></span>{/if}
		</span>
		<span class="line"></span>
	</span>
	<div class="body">
		<p class="title">
			{#if time}<span class="t-inline">{`${time} `}</span>{/if}{title}
		</p>
		{#if children}{@render children()}{/if}
	</div>
</li>

<style>
	.step {
		display: grid;
		grid-template-columns: 64px 28px minmax(0, 1fr);
		gap: 0 14px;
	}
	.time {
		padding-top: 3px;
		text-align: right;
		font-size: var(--fs-sm);
		color: var(--text-lo);
		font-variant-numeric: tabular-nums;
	}
	.rail {
		display: flex;
		flex-direction: column;
		align-items: center;
	}
	.node {
		display: grid;
		place-items: center;
		flex: none;
		width: 28px;
		height: 28px;
		border-radius: 50%;
		color: var(--step-color);
		background: color-mix(in srgb, var(--step-color) 14%, transparent);
	}
	.node :global(svg) {
		width: 15px;
		height: 15px;
	}
	.dot {
		width: 8px;
		height: 8px;
		border-radius: 50%;
		background: currentColor;
	}
	.line {
		flex: 1;
		width: 2px;
		margin: 4px 0;
		background: var(--line-soft);
	}
	.step:last-child .line {
		visibility: hidden;
	}
	.body {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 2px 0 26px;
		min-width: 0;
		color: var(--text-md);
	}
	.title {
		margin: 0;
		font-weight: 600;
		font-size: var(--fs-lg);
		color: var(--text-hi);
	}
	/* The time column is decorative; this copy is what screen readers hear, and what phones show. */
	.t-inline {
		position: absolute;
		width: 1px;
		height: 1px;
		overflow: hidden;
		clip-path: inset(50%);
		white-space: nowrap;
	}
	@media (max-width: 719.98px) {
		.step {
			grid-template-columns: 28px minmax(0, 1fr);
			gap: 0 12px;
		}
		.time {
			display: none;
		}
		.t-inline {
			position: static;
			width: auto;
			height: auto;
			overflow: visible;
			clip-path: none;
			margin-right: 8px;
			font-size: var(--fs-sm);
			font-weight: 500;
			color: var(--text-lo);
			font-variant-numeric: tabular-nums;
		}
	}
</style>
