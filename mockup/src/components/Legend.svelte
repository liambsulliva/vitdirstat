<script lang="ts">
	import { formatSize } from '../core';
	import { app } from '../lib/app.svelte';
	import { TOKENS, categoryColour } from '../lib/palette';

	const rows = $derived.by(() => {
		void app.version;
		return app.legendRows();
	});
	let items: HTMLElement[] = $state([]);

	$effect(() => {
		if (app.focus === 'sidebar') items[app.legendIndex]?.scrollIntoView({ block: 'nearest' });
	});

	function isSolo(cat: number, sub: number): boolean {
		return app.highlight?.cat === cat && app.highlight?.sub === sub;
	}

	function isGrey(cat: number, sub: number): boolean {
		const h = app.highlight;
		if (!h) return false;
		return h.cat !== cat || (h.sub >= 0 && h.sub !== sub);
	}
</script>

<ul class="no-scrollbar min-h-0 flex-1 overflow-y-auto py-1" aria-label="Legend">
	{#each rows as row, i (`${row.cat}.${row.sub}`)}
		<li
			bind:this={items[i]}
			class="flex h-[36px] items-center {app.focus === 'sidebar' && app.legendIndex === i
				? 'bg-hover'
				: ''}"
		>
			{#if row.sub < 0}
				<button
					class="flex h-full w-[32px] shrink-0 items-center justify-center text-meta text-muted hover:text-fg"
					aria-label={app.expanded.has(row.cat) ? 'Collapse' : 'Expand'}
					aria-expanded={app.expanded.has(row.cat)}
					onclick={() => app.toggleExpanded(row.cat)}
				>
					<span
						class="inline-block transition-transform duration-150 {app.expanded.has(row.cat)
							? 'rotate-90'
							: ''}"
					>
						›
					</span>
				</button>
			{:else}
				<span class="w-[52px] shrink-0"></span>
			{/if}
			<button
				class="flex h-full min-w-0 flex-1 items-center gap-2.5 pr-4 text-left text-meta"
				aria-pressed={isSolo(row.cat, row.sub)}
				onclick={() => {
					app.legendIndex = i;
					app.solo(row);
				}}
			>
				<span
					class="size-3 shrink-0"
					style="background: {isGrey(row.cat, row.sub)
						? TOKENS[app.theme].greyed
						: categoryColour(app.theme, row.cat, row.sub)}"
				></span>
				<span
					class="min-w-0 flex-1 truncate {isSolo(row.cat, row.sub) ? 'font-bold' : ''} {isGrey(
						row.cat,
						row.sub
					)
						? 'text-muted'
						: ''}"
				>
					{row.sub < 0 ? app.categoryNames[row.cat] : app.label(row.cat, row.sub).split(' › ')[1]}
				</span>
				<span class="shrink-0 text-muted tabular-nums">{formatSize(row.size)}</span>
			</button>
		</li>
	{/each}
</ul>
