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
		const note = app.note(id);
		const src = app.source(id);
		const path = src >= 0 ? app.model.tree.path(src) : app.tree().path(id);
		return note.level === 'caution' ? `${path} · ${note.text}` : path;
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
		<span class="text-muted">
			{formatCount(rows.length, 'item', 'items')} · {formatSize(total)}
		</span>
	</div>
	{#if rows.length === 0}
		<div class="flex flex-col gap-2 px-6 py-6">
			<p class="text-body">Nothing marked.</p>
			<p class="max-w-[520px] text-meta text-muted">
				Press □ on a tile or a row to queue it for deletion. Locked items explain why they can't be
				marked.
			</p>
		</div>
	{:else}
		<ul class="no-scrollbar min-h-0 flex-1 overflow-y-auto">
			{#each rows as row, i (row.id)}
				<NodeRow
					id={row.id}
					size={row.size}
					detail={detail(row.id)}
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
