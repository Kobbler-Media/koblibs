<script lang="ts">
	import AreaChart from './AreaChart.svelte';

	let {
		values,
		label,
		width = '96px',
		height = 28,
		fill = true,
		max,
		color
	}: {
		values: number[];
		label?: string;
		width?: string;
		height?: number;
		fill?: boolean;
		max?: number;
		color?: string;
	} = $props();
</script>

<span class="spark" style:width><AreaChart {values} {label} {height} {fill} {max} {color} /></span>

<style>
	.spark {
		display: inline-block;
		flex: none;
		vertical-align: middle;
	}
</style>
