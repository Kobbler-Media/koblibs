<script lang="ts">
	import type { Tone } from './tone';
	let { label, tone }: { label: string; tone: Tone } = $props();
</script>

<span class="pill {tone}"><span class="dot"></span>{label}</span>

<style>
	.ok {
		color: var(--ok);
	}
	.warn {
		color: var(--warn);
	}
	.want {
		color: var(--acc-wanted);
	}
	.busy {
		color: var(--acc-down);
	}
	.bad {
		color: var(--err);
	}
	.quiet {
		color: var(--text-lo);
	}
</style>
