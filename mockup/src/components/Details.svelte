<script lang="ts">
	import { computeSizes, formatCount, formatSize, type NodeId } from '../core';
	import { app } from '../lib/app.svelte';
	import { noteSentence, ruleName } from '../lib/explain';
	import Panel from './Panel.svelte';

	interface DetailsProps {
		target: NodeId;
	}

	let { target }: DetailsProps = $props();

	const rows = $derived.by(() => {
		const d = app.data;
		const m = app.model;
		const src = app.source(target);
		const tree = m.tree;
		const sized = (metric: 'disk' | 'logical') =>
			computeSizes(tree, {
				metric,
				cat: m.cls.cat,
				include: (id) => m.deleted[id] === 0 && m.freed[id] === 0
			});
		const out: [string, string][] = [];
		if (src >= 0) {
			const disk = sized('disk');
			const logical = sized('logical');
			out.push(['Path', tree.path(src)]);
			out.push(['Space on disk', formatSize(disk.value[src])]);
			out.push(['Logical size', formatSize(logical.value[src])]);
			if (tree.isDir[src]) out.push(['Files', formatCount(disk.files[src], 'file', 'files')]);
			if (tree.mtime[src])
				out.push(['Modified', new Date(tree.mtime[src]!).toLocaleString('en-GB')]);
			if (tree.error[src]) out.push(['Scan', `Could not open this folder (${tree.error[src]})`]);
		} else {
			out.push(['Size', formatSize(d.live.value[target])]);
		}
		out.push(['Category', app.label(d.cls.cat[target], d.cls.sub[target])]);
		if (src >= 0) out.push(['Rule', ruleName(m.cls.rule[src])]);
		const key = d.cls.owner[target];
		const title = key ? m.titles.get(key) : undefined;
		if (title) {
			const confidence = d.cls.confidence[target];
			const match =
				confidence > 0 && confidence < 0.99 ? `, ${Math.round(confidence * 100)}% match` : '';
			out.push(['Owner', `${title.name}${title.titleId ? ` (${title.titleId})` : ''}${match}`]);
			if (title.devices.length > 1) out.push(['Devices', title.devices.join(', ')]);
		}
		const note = noteSentence(app.note(target));
		if (note) out.push(['Protection', note]);
		return out;
	});
</script>

<Panel label="Details" width={600}>
	<h2 class="truncate border-b border-line px-6 py-4 text-heading font-bold tracking-[-0.02em]">
		{app.tree().name[target]}
	</h2>
	<dl
		class="no-scrollbar grid grid-cols-[136px_1fr] gap-x-4 gap-y-2 overflow-y-auto px-6 py-4 text-meta"
	>
		{#each rows as [label, value] (label)}
			<dt class="text-muted">{label}</dt>
			<dd class="break-words">{value}</dd>
		{/each}
	</dl>
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<span class="font-bold text-fg">○</span> Close
	</p>
</Panel>
