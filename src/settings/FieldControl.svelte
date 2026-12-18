<script lang="ts">
	import Icon from '../components/Icon.svelte';
	import type { FieldDef } from './catalog';
	import type { Draft } from './form';
	import Switch from './Switch.svelte';

	let { field, value, id, disabled = false, onchange }: { field: FieldDef; value: Draft; id: string; disabled?: boolean; onchange: (v: Draft) => void } = $props();
	let reveal = $state(false);
</script>

{#if field.kind === 'toggle'}
	<Switch {id} checked={value === true} label={field.label} {disabled} onchange={(v) => onchange(v)} />
{:else if field.kind === 'select'}
	<select {id} class="select" value={String(value)} {disabled} onchange={(e) => onchange(e.currentTarget.value)}>
		{#each field.options ?? [] as o (o.value)}
			<option value={o.value}>{o.label}</option>
		{/each}
		{#if !(field.options ?? []).some((o) => o.value === String(value))}
			<option value={String(value)}>{value === '' ? 'Not set' : String(value)}</option>
		{/if}
	</select>
{:else if field.kind === 'number'}
	<span class="num">
		<input
			{id}
			class="input"
			type="number"
			inputmode="decimal"
			min={field.min}
			max={field.max}
			step={field.step ?? 'any'}
			value={String(value)}
			{disabled}
			oninput={(e) => onchange(e.currentTarget.value)}
		/>
		{#if field.unit}<span class="unit">{field.unit}</span>{/if}
	</span>
{:else}
	<span class="text">
		<input
			{id}
			class="input"
			type={field.kind === 'secret' && !reveal ? 'password' : 'text'}
			autocomplete="off"
			spellcheck="false"
			placeholder={field.placeholder}
			value={String(value)}
			{disabled}
			oninput={(e) => onchange(e.currentTarget.value)}
		/>
		{#if field.kind === 'secret'}
			<button type="button" class="icon-btn" aria-label={reveal ? 'Hide' : 'Show'} aria-pressed={reveal} onclick={() => (reveal = !reveal)}>
				<Icon name={reveal ? 'eye-off' : 'eye'} size={18} />
			</button>
		{/if}
	</span>
{/if}

<style>
	.select {
		width: min(320px, 100%);
	}
	.num {
		display: inline-flex;
		align-items: center;
		gap: 8px;
	}
	.num .input {
		width: 120px;
	}
	.unit {
		color: var(--text-lo);
		font-size: var(--fs-sm);
	}
	.text {
		display: flex;
		align-items: center;
		gap: 4px;
		width: min(340px, 100%);
	}
	@media (max-width: 600px) {
		.select,
		.text {
			width: 100%;
		}
	}
</style>
