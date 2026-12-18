<script lang="ts">
	export type CheckState = 'ok' | 'warn' | 'err' | 'pending';
	export type Check = { state: CheckState; title: string; body?: string };

	let { items, label }: { items: Check[]; label?: string } = $props();

	const SAID: Record<CheckState, string> = {
		ok: 'Passed',
		warn: 'Warning',
		err: 'Failed',
		pending: 'Checking'
	};
</script>

<ul class="checks" aria-label={label}>
	{#each items as c, i (i)}
		<li class={c.state}>
			<span class="tick" aria-hidden="true">
				<svg
					viewBox="0 0 24 24"
					width="13"
					height="13"
					fill="none"
					stroke="currentColor"
					stroke-width="2"
					stroke-linecap="round"
					stroke-linejoin="round"
				>
					{#if c.state === 'ok'}<path d="m5 12 4.5 4.5L19 7" />
					{:else if c.state === 'warn'}<path d="M12 6v7M12 17.5v.5" />
					{:else if c.state === 'err'}<path d="M7 7l10 10M17 7 7 17" />
					{:else}<circle cx="12" cy="12" r="7" /><path d="M12 8.5V12l2.5 1.5" />{/if}
				</svg>
			</span>
			<div>
				<p class="title"><span class="sr-only">{`${SAID[c.state]}: `}</span>{c.title}</p>
				{#if c.body}<p class="body">{c.body}</p>{/if}
			</div>
		</li>
	{/each}
</ul>

<style>
	.checks {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 10px;
	}
	li {
		display: flex;
		align-items: flex-start;
		gap: 10px;
		--c: var(--text-lo);
	}
	.ok {
		--c: var(--ok);
	}
	.warn {
		--c: var(--warn);
	}
	.err {
		--c: var(--err);
	}
	.tick {
		display: grid;
		place-items: center;
		flex: none;
		width: 22px;
		height: 22px;
		margin-top: 1px;
		border-radius: 50%;
		color: var(--c);
		background: color-mix(in srgb, var(--c) 14%, transparent);
	}
	p {
		margin: 0;
	}
	.title {
		font-size: var(--fs-sm);
		font-weight: 600;
		color: var(--text-hi);
	}
	.body {
		font-size: var(--fs-xs);
		color: var(--text-lo);
	}
	.sr-only {
		position: absolute;
		width: 1px;
		height: 1px;
		overflow: hidden;
		clip-path: inset(50%);
		white-space: nowrap;
	}
</style>
