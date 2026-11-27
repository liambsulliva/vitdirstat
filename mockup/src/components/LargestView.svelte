<script lang="ts">
	import { NO_NODE, type NodeId } from '../core';
	import { app } from '../lib/app.svelte';
	import NodeRow from './NodeRow.svelte';

	const rows = $derived.by(() => {
		void app.version;
		void app.nav().root;
		return app.largestRows();
	});

	function detail(id: NodeId): string {
		const d = app.data;
		const tree = d.tree;
		if (d.libKind?.[id] === 'title') {
			const key = d.libTitle?.[id];
			const title = key ? app.model.titles.get(key) : undefined;
			const label = app.label(d.cls.cat[id], d.cls.sub[id]);
			return title?.titleId ? `${label} · ${title.titleId}` : label;
		}
		const src = app.source(id);
		if (src !== NO_NODE && d.tab === 'library')
			return app.model.tree.path(app.model.tree.parent[src]);
		return tree.path(tree.parent[id]);
	}

	function handleSelect(i: number) {
		const nav = app.nav();
		if (nav.list === i) app.openRow(rows[i].id);
		else nav.list = i;
	}
</script>

<div class="flex h-full flex-col">
	<div
		class="flex h-[40px] shrink-0 items-center justify-between border-b border-line px-6 text-meta"
	>
		<span class="font-bold">Largest in {app.tree().name[app.nav().root]}</span>
		<span class="text-muted">
			{app.tab === 'library' ? 'Titles by combined size' : 'Files and folders by size'}
		</span>
	</div>
	{#if rows.length === 0}
		<p class="px-6 py-4 text-meta text-muted">Nothing here yet.</p>
	{:else}
		<ul class="no-scrollbar min-h-0 flex-1 overflow-y-auto">
			{#each rows as row, i (row.id)}
				<NodeRow
					id={row.id}
					size={row.size}
					detail={detail(row.id)}
					isSelected={app.nav().list === i && app.focus === 'main'}
					onselect={() => handleSelect(i)}
				/>
			{/each}
		</ul>
	{/if}
</div>
