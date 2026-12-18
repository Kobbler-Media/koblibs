<script lang="ts" module>
	export type FolderListing = {
		path: string;
		parent: string | null;
		folders: { name: string; path: string }[];
	};
</script>

<script lang="ts">
	import { onMount } from 'svelte';
	import Modal from './Modal.svelte';
	import Icon from './Icon.svelte';
	import { pathCrumbs } from '../utils/path';
	import { errorText } from '../utils/error-text';

	let {
		title = 'Pick a folder',
		start,
		browse,
		onSelect,
		onClose
	}: {
		title?: string;
		/** Opens here; the server's default (usually /) when empty. */
		start?: string;
		browse: (path?: string) => Promise<FolderListing>;
		onSelect: (path: string) => void;
		onClose: () => void;
	} = $props();

	let listing = $state<FolderListing | null>(null);
	let error = $state('');
	let busy = $state(false);

	async function open(path?: string) {
		busy = true;
		error = '';
		try {
			listing = await browse(path);
		} catch (e) {
			error = errorText(e, "Couldn't open that folder.");
		} finally {
			busy = false;
		}
	}

	onMount(() => void open(start || undefined));

	const crumbs = $derived(listing ? pathCrumbs(listing.path) : []);
</script>

<Modal {title} {onClose} width="560px" sheet bottomSheet>
	<nav class="crumbs" aria-label="Folder path">
		{#each crumbs as c, i (c.path)}
			{#if i > 1}<span class="sep" aria-hidden="true">/</span>{/if}
			<button
				type="button"
				class="crumb"
				disabled={busy}
				aria-current={i === crumbs.length - 1 ? 'location' : undefined}
				onclick={() => open(c.path)}
			>
				{c.name}
			</button>
		{/each}
	</nav>
	{#if error}<p class="err" role="alert">{error}</p>{/if}
	<ul class="list" aria-busy={busy}>
		{#if listing?.parent}
			<li>
				<button
					type="button"
					class="row"
					disabled={busy}
					onclick={() => open(listing?.parent ?? undefined)}
				>
					<Icon name="corner-left-up" size={18} /><span>Up one folder</span>
				</button>
			</li>
		{/if}
		{#each listing?.folders ?? [] as f (f.path)}
			<li>
				<button type="button" class="row" disabled={busy} onclick={() => open(f.path)}>
					<Icon name="folder" size={18} /><span>{f.name}</span>
				</button>
			</li>
		{/each}
		{#if listing && listing.folders.length === 0}
			<li class="none">No folders in here.</li>
		{/if}
	</ul>
	{#snippet footer()}
		<button type="button" class="btn btn-quiet" onclick={onClose}>Cancel</button>
		<button
			type="button"
			class="btn btn-primary"
			disabled={!listing || busy}
			onclick={() => listing && onSelect(listing.path)}
		>
			Use this folder
		</button>
	{/snippet}
</Modal>

<style>
	.crumbs {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 2px;
		margin-bottom: 12px;
		font-size: var(--fs-sm);
	}
	.crumb {
		position: relative;
		padding: 4px 6px;
		border-radius: var(--r1);
		color: var(--text-md);
		overflow-wrap: anywhere;
	}
	.crumb::after {
		content: '';
		position: absolute;
		inset: -8px 0;
	}
	.crumb[aria-current] {
		color: var(--text-hi);
		font-weight: 600;
	}
	.crumb:hover:not(:disabled) {
		background: var(--elev2);
	}
	.sep {
		color: var(--text-xlo);
	}
	.list {
		list-style: none;
		margin: 0;
		padding: 0;
		border: 1px solid var(--line-soft);
		border-radius: var(--r2);
		max-height: min(50dvh, 420px);
		overflow-y: auto;
	}
	.list li + li {
		border-top: 1px solid var(--line-soft);
	}
	.row {
		display: flex;
		align-items: center;
		gap: 10px;
		width: 100%;
		min-height: var(--hit);
		padding: 0 12px;
		text-align: left;
		color: var(--text-hi);
	}
	.row :global(svg) {
		color: var(--text-lo);
		flex: none;
	}
	.row span {
		min-width: 0;
		overflow-wrap: anywhere;
	}
	.row:hover:not(:disabled) {
		background: var(--elev2);
	}
	.none {
		padding: 12px;
		color: var(--text-lo);
	}
	.err {
		color: var(--err);
		font-size: var(--fs-sm);
		margin-bottom: 8px;
	}
</style>
