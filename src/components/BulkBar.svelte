<script lang="ts">
	import type { Snippet } from 'svelte';
	import Icon from './Icon.svelte';
	import Menu from './Menu.svelte';
	import ActionSheet from './ActionSheet.svelte';

	let {
		label,
		count,
		detail,
		actions,
		more,
		onSelectAll,
		selectAll = 'Select all',
		onClear
	}: {
		/** What the bar acts on, for screen readers: "Selected episodes". */
		label: string;
		count: string;
		detail?: string;
		/** The two primary buttons. */
		actions: Snippet;
		/** menuitem buttons: a menu above the bar on wide screens, a sheet from the bottom on phones. */
		more?: Snippet;
		/** Left out once everything is selected. */
		onSelectAll?: () => void;
		selectAll?: string;
		onClear: () => void;
	} = $props();

	let open = $state(false);
	let width = $state(1440);
	const phone = $derived(width < 700);
</script>

<svelte:window bind:innerWidth={width} />

<div class="bar" role="toolbar" aria-label={label}>
	<div class="what">
		<div class="count">
			<strong>{count}</strong>
			{#if onSelectAll}
				<button type="button" class="all" onclick={onSelectAll}>{selectAll}</button>
			{/if}
		</div>
		{#if detail}<span class="detail">{detail}</span>{/if}
	</div>
	<div class="acts">
		{@render actions()}
		{#if more}
			<div class="more">
				<button
					type="button"
					class="btn btn-quiet"
					aria-haspopup="menu"
					aria-expanded={open}
					onclick={() => (open = !open)}
				>
					More{#if !phone}<Icon name="chevron-up" size={16} />{/if}
				</button>
				{#if !phone}
					<Menu
						{open}
						onClose={() => (open = false)}
						label="More actions"
						placement="above"
						width="320px"
					>
						{@render more()}
					</Menu>
				{/if}
			</div>
		{/if}
		<button type="button" class="icon-btn clear" aria-label="Clear selection" onclick={onClear}>
			<Icon name="x" size={20} />
		</button>
	</div>
</div>

{#if open && phone && more}
	<ActionSheet title={count} {detail} onClose={() => (open = false)}>{@render more()}</ActionSheet>
{/if}

<style>
	.bar {
		position: sticky;
		bottom: calc(16px + env(safe-area-inset-bottom, 0px));
		z-index: var(--z-menu);
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 10px 16px;
		margin-top: 16px;
		padding: 10px 10px 10px 18px;
		border-radius: var(--r4);
		background: var(--elev2);
		border: 1px solid var(--line);
		box-shadow: var(--shadow-lift);
	}
	.what {
		display: flex;
		flex-direction: column;
		gap: 2px;
		flex: 1 1 220px;
		min-width: 0;
	}
	.count {
		display: flex;
		flex-wrap: wrap;
		align-items: baseline;
		gap: 0 14px;
	}
	.all {
		padding: 4px 0;
		color: var(--action);
		font-size: var(--fs-sm);
		font-weight: 600;
	}
	.detail {
		font-size: var(--fs-sm);
		color: var(--text-lo);
	}
	.acts {
		display: flex;
		align-items: center;
		gap: 8px;
	}
	.more {
		position: relative;
	}
	.more :global([role='menuitem']) {
		flex-direction: column;
		align-items: flex-start;
		justify-content: center;
		gap: 2px;
		min-height: 52px;
		padding: 6px 12px;
	}
	.more :global([role='menuitem'][disabled]) {
		color: var(--text-xlo);
	}
	.more :global([role='menuitem'] .hint) {
		margin-left: 0;
		font-size: var(--fs-xs);
	}
	@media (max-width: 699px) {
		.bar {
			bottom: calc(72px + env(safe-area-inset-bottom, 0px));
			padding: 10px;
		}
		.what {
			flex-basis: calc(100% - 60px);
			padding-left: 6px;
		}
		.acts {
			flex: 1 1 100%;
		}
		.acts > :global(.btn),
		.more {
			flex: 1 1 0;
		}
		.more > :global(.btn) {
			width: 100%;
			justify-content: center;
		}
		.clear {
			position: absolute;
			top: 6px;
			right: 6px;
		}
	}
</style>
