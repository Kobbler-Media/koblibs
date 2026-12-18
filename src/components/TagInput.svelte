<script lang="ts">
	import { addTags, removeTag } from '../utils/tags';

	let {
		tags = $bindable([]),
		label,
		placeholder = 'Add…',
		id,
		onchange
	}: {
		tags: string[];
		/** Names the field for screen readers when no visible label points at id. */
		label: string;
		placeholder?: string;
		/** For a <label for>. */
		id?: string;
		onchange?: (tags: string[]) => void;
	} = $props();

	let draft = $state('');

	function set(next: string[]) {
		if (next.length === tags.length && next.every((t, i) => t === tags[i])) return;
		tags = next;
		onchange?.(next);
	}

	function commit() {
		set(addTags(tags, draft));
		draft = '';
	}

	function onkeydown(e: KeyboardEvent) {
		if (e.key === 'Enter' || e.key === ',') {
			e.preventDefault();
			commit();
		} else if (e.key === 'Backspace' && draft === '' && tags.length) {
			set(removeTag(tags, tags.length - 1));
		}
	}
</script>

<div class="tags">
	<ul aria-label={label}>
		{#each tags as t, i (t)}
			<li class="tag">
				<span>{t}</span>
				<button type="button" aria-label="Remove {t}" onclick={() => set(removeTag(tags, i))}>
					<svg
						viewBox="0 0 24 24"
						width="14"
						height="14"
						fill="none"
						stroke="currentColor"
						stroke-width="2"
						stroke-linecap="round"
						aria-hidden="true"
					>
						<path d="M7 7l10 10M17 7 7 17" />
					</svg>
				</button>
			</li>
		{/each}
	</ul>
	<input
		{id}
		class="entry"
		aria-label={label}
		{placeholder}
		bind:value={draft}
		{onkeydown}
		onblur={commit}
		enterkeyhint="done"
	/>
</div>

<style>
	.tags {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
		min-height: var(--hit);
		padding: 6px 8px;
		border-radius: var(--r2);
		border: 1px solid var(--line);
		background: var(--elev1);
	}
	.tags:focus-within {
		border-color: var(--action);
	}
	ul {
		display: contents;
		list-style: none;
	}
	.tag {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		height: 30px;
		padding: 0 4px 0 12px;
		border-radius: var(--pill);
		background: var(--elev2);
		font-size: var(--fs-sm);
		font-weight: 550;
		color: var(--text-hi);
		max-width: 100%;
	}
	.tag span {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	button {
		position: relative;
		display: grid;
		place-items: center;
		flex: none;
		width: 22px;
		height: 22px;
		border-radius: 50%;
		color: var(--text-lo);
	}
	button:hover {
		color: var(--text-hi);
		background: var(--elev3);
	}
	/* Drawn at 22px; the target reaches --hit. */
	button::after {
		content: '';
		position: absolute;
		inset: calc((var(--hit) - 22px) / -2);
	}
	.entry {
		flex: 1 1 120px;
		min-width: 0;
		min-height: 32px;
		border: 0;
		background: none;
		color: var(--text-hi);
		font: inherit;
		outline: none;
	}
</style>
