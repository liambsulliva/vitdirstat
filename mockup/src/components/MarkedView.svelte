<script lang="ts">
	import { formatCount, formatSize, type NodeId } from '../core';
	import { app } from '../lib/app.svelte';
	import NodeRow from './NodeRow.svelte';

	const rows = $derived.by(() => {
		void app.version;
		return app.markedRows();
	});
	const total = $derived(rows.reduce((sum, r) => sum + r.size, 0));
	const tabName = $derived(app.tab === 'folders' ? 'Folders' : 'Library');

	function detail(id: NodeId): string {
		const src = app.source(id);
		return src >= 0 ? app.model.tree.path(src) : app.tree().path(id);
	}

	function withDate(id: NodeId, text: string): string {
		if (app.sortKey !== 'date') return text;
		const time = app.modified(id);
		if (!time) return text;
		const date = new Date(time).toLocaleDateString('en-GB', {
			day: 'numeric',
			month: 'short',
			year: 'numeric'
		});
		return `${date}, ${text}`;
	}

	function handleSelect(i: number) {
		const nav = app.nav();
		if (nav.mark === i) app.openRow(rows[i].id);
		else nav.mark = i;
	}
</script>

<div class="flex h-full flex-col">
	<div
		class="flex h-[40px] shrink-0 items-center justify-between border-b border-line px-6 text-meta"
	>
		<span class="font-bold">Marked in {tabName}</span>
		<span class="flex gap-4">
			<button
				class="shrink-0 text-muted hover:text-fg"
				onclick={() => app.setSort(app.sortKey, !app.isSortReversed)}
			>
				{app.sortLabel().key}, {app.sortLabel().order}
			</button>
			<span class="text-muted">
				{formatCount(rows.length, 'item', 'items')}, {formatSize(total)}
			</span>
		</span>
	</div>
	{#if rows.length > 0}
		<ul class="no-scrollbar min-h-0 flex-1 overflow-y-auto">
			{#each rows as row, i (row.id)}
				<NodeRow
					id={row.id}
					size={row.size}
					detail={withDate(row.id, detail(row.id))}
					isSelected={app.nav().mark === i && app.focus === 'main'}
					onselect={() => handleSelect(i)}
				/>
			{/each}
			<li>
				<button
					class="relative flex h-[56px] w-full items-center justify-between px-6 text-left text-body font-bold {app.nav()
						.mark === rows.length && app.focus === 'main'
						? 'bg-hover'
						: 'hover:bg-hover/50'}"
					onclick={() => {
						app.nav().mark = rows.length;
						app.openDelete();
					}}
				>
					<span>Delete {formatCount(rows.length, 'item', 'items')}…</span>
					<span class="tabular-nums">{formatSize(total)}</span>
					{#if app.nav().mark === rows.length && app.focus === 'main'}
						<span class="pointer-events-none absolute inset-[2px] border-2 border-fg"></span>
					{/if}
				</button>
			</li>
		</ul>
	{/if}
</div>
