<script lang="ts" generics="H extends SettingsHit">
	import Icon from '../components/Icon.svelte';
	import type { SettingsHit } from './search';

	let {
		search,
		href,
		place,
		go,
		compact = false
	}: {
		search: (query: string, limit: number) => Promise<H[]>;
		href: (hit: H) => string;
		/** Where the setting lives, for the line under its name. */
		place: (hit: H) => string;
		go: (href: string) => void;
		compact?: boolean;
	} = $props();

	let q = $state('');
	let hits = $state<H[]>([]);
	let failed = $state(false);
	let searched = $state('');
	let active = $state(0);
	let open = $state(false);
	const id = $props.id();

	$effect(() => {
		const query = q.trim();
		if (!query) {
			hits = [];
			searched = '';
			return;
		}
		const t = setTimeout(async () => {
			try {
				const found = await search(query, compact ? 8 : 12);
				if (q.trim() !== query) return;
				hits = found;
				failed = false;
			} catch {
				failed = true;
			}
			searched = query;
			active = 0;
		}, 150);
		return () => clearTimeout(t);
	});

	function pick(h: H) {
		open = false;
		q = '';
		go(href(h));
	}

	function onkeydown(e: KeyboardEvent) {
		if (e.key === 'ArrowDown' && hits.length) {
			e.preventDefault();
			open = true;
			active = (active + 1) % hits.length;
		} else if (e.key === 'ArrowUp' && hits.length) {
			e.preventDefault();
			active = (active - 1 + hits.length) % hits.length;
		} else if (e.key === 'Enter' && hits[active]) {
			e.preventDefault();
			pick(hits[active]);
		} else if (e.key === 'Escape') {
			open = false;
		}
	}

	const showList = $derived(
		open && !!q.trim() && (hits.length > 0 || searched === q.trim() || failed)
	);
</script>

<div class={['find', { compact }]} role="search">
	<label class="box">
		<Icon name="search" size={compact ? 16 : 20} />
		<input
			type="search"
			placeholder="Find a setting"
			aria-label="Find a setting"
			role="combobox"
			aria-expanded={showList}
			aria-controls="{id}-list"
			aria-activedescendant={showList && hits[active] ? `${id}-${active}` : undefined}
			autocomplete="off"
			bind:value={q}
			onfocus={() => (open = true)}
			oninput={() => (open = true)}
			onblur={() => setTimeout(() => (open = false), 150)}
			{onkeydown}
		/>
	</label>
	{#if showList}
		<ul class="list" id="{id}-list" role="listbox" aria-label="Matching settings">
			{#each hits as h, i (h.id)}
				<li role="option" id="{id}-{i}" aria-selected={i === active}>
					<a
						href={href(h)}
						class={{ active: i === active }}
						onmousedown={(e) => e.preventDefault()}
						onclick={(e) => {
							e.preventDefault();
							pick(h);
						}}
					>
						<span class="label">{h.label}</span>
						<span class="place">{place(h)}{h.advanced ? ' · Advanced' : ''}</span>
						{#if !compact && h.help}<span class="help">{h.help}</span>{/if}
					</a>
				</li>
			{:else}
				<li class="none" role="presentation">
					{failed
						? 'Search is not answering. Try again in a moment.'
						: `Nothing matches "${q.trim()}".`}
				</li>
			{/each}
		</ul>
	{/if}
</div>

<style>
	.find {
		position: relative;
		max-width: 640px;
	}
	.box {
		display: flex;
		align-items: center;
		gap: 10px;
		min-height: 52px;
		padding: 0 16px;
		border-radius: var(--pill);
		background: var(--elev1);
		border: 1px solid var(--line);
		color: var(--text-lo);
	}
	.box:focus-within {
		border-color: var(--action);
	}
	.compact .box {
		min-height: var(--hit);
		padding: 0 12px;
		gap: 8px;
	}
	input {
		flex: 1;
		min-width: 0;
		height: 100%;
		border: 0;
		background: none;
		color: var(--text-hi);
		font: inherit;
		font-size: var(--fs-md);
		outline: none;
	}
	.compact input {
		font-size: var(--fs-sm);
	}
	.list {
		position: absolute;
		z-index: var(--z-menu);
		top: calc(100% + 6px);
		left: 0;
		right: 0;
		max-height: min(60vh, 520px);
		overflow-y: auto;
		margin: 0;
		padding: 6px;
		list-style: none;
		border-radius: var(--r3);
		background: var(--elev2);
		border: 1px solid var(--line);
		box-shadow: var(--shadow-lift);
	}
	.compact .list {
		right: auto;
		width: min(420px, calc(100vw - 32px));
	}
	a {
		display: flex;
		flex-direction: column;
		gap: 2px;
		min-height: var(--hit);
		padding: 10px 12px;
		border-radius: var(--r2);
		color: inherit;
	}
	a.active,
	a:hover {
		background: var(--elev3);
	}
	.label {
		font-weight: 600;
		color: var(--text-hi);
	}
	.place {
		font-size: var(--fs-xs);
		color: var(--text-lo);
	}
	.help {
		font-size: var(--fs-sm);
		color: var(--text-md);
	}
	.none {
		padding: 12px;
		color: var(--text-lo);
	}
</style>
