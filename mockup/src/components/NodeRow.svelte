<script lang="ts">
	import { FLAG_VIRTUAL, dominantCategory, formatSize, type NodeId } from '../core';
	import { app } from '../lib/app.svelte';
	import { TOKENS, categoryColour } from '../lib/palette';
	import { fit } from '../lib/fit';

	interface NodeRowProps {
		id: NodeId;
		size: number;
		detail: string;
		isSelected: boolean;
		onselect: () => void;
	}

	let { id, size, detail, isSelected, onselect }: NodeRowProps = $props();
	let el: HTMLElement;

	const colour = $derived.by(() => {
		const d = app.data;
		if (app.isFreed(id)) return TOKENS[app.theme].card;
		if (app.isDimmed(id)) return TOKENS[app.theme].greyed;
		if (d.tree.isDir[id])
			return categoryColour(app.theme, dominantCategory(d.sizes, id, d.cls.cat[id]));
		return categoryColour(app.theme, d.cls.cat[id], d.cls.sub[id]);
	});
	const isMarked = $derived(app.marks[app.tab].has(id));
	const isFreed = $derived(app.isFreed(id));
	const isDimmed = $derived(app.isDimmed(id));

	$effect(() => {
		if (isSelected) el.scrollIntoView({ block: 'nearest' });
	});
</script>

<li bind:this={el}>
	<button
		class="relative flex h-[48px] w-full items-center gap-3 px-6 text-left {isSelected
			? 'bg-hover'
			: 'hover:bg-hover/50'}"
		onclick={onselect}
	>
		<span
			class="size-3 shrink-0 {isFreed ? 'border border-muted' : ''}"
			style="background: {colour}"
		></span>
		<span class="flex min-w-0 flex-1 flex-col">
			<span class="truncate text-meta font-medium {isDimmed || isFreed ? 'text-muted' : ''}">
				{app.tree().name[id]}{app.tree().isDir[id] && !(app.tree().flags[id] & FLAG_VIRTUAL)
					? '/'
					: ''}
			</span>
			<span class="truncate text-small text-muted" use:fit>{detail}</span>
		</span>
		{#if isMarked}
			<span class="text-small font-bold">Marked</span>
		{/if}
		<span
			class="w-[88px] shrink-0 text-right text-meta tabular-nums {isDimmed ? 'text-muted' : ''}"
		>
			{isFreed ? 'Freed' : formatSize(size)}
		</span>
		{#if isSelected}
			<span class="pointer-events-none absolute inset-[2px] border-2 border-fg"></span>
		{/if}
	</button>
</li>
