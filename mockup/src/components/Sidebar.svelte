<script lang="ts">
	import {
		NO_NODE,
		RULE_NONE,
		dominantCategory,
		formatCount,
		formatShare,
		formatSize
	} from '../core';
	import { app } from '../lib/app.svelte';
	import { noteSentence } from '../lib/explain';
	import Legend from './Legend.svelte';

	const details = $derived.by(() => {
		void app.version;
		void app.frame;
		const d = app.data;
		const nav = app.nav();
		const whole = d.sizes.value[nav.root];
		const id = app.target();
		if (id === NO_NODE) {
			const tile = app.views[app.tab] === 'map' ? app.selectedTile() : null;
			if (tile && app.isPlaceholder(tile.node)) {
				return {
					name: d.tree.name[tile.node],
					size: `${formatSize(d.sizes.value[tile.node])} · ${formatShare(d.sizes.value[tile.node], whole)}`,
					category: 'Shrinks as the scan reaches more files',
					owner: null,
					note: null
				};
			}
			if (!tile?.small) return null;
			return {
				name: formatCount(tile.small.count, 'small file', 'small files'),
				size: `${formatSize(tile.small.size)} · ${formatShare(tile.small.size, whole)}`,
				category: 'Too small to draw one by one',
				owner: null,
				note: null
			};
		}
		const tree = d.tree;
		const isFreed = app.isFreed(id);
		const size = d.sizes.value[id];
		let category = app.label(d.cls.cat[id], d.cls.sub[id]);
		if (tree.isDir[id] && d.cls.rule[id] === RULE_NONE && d.libKind === null) {
			category = `Mixed, mostly ${app.categoryNames[dominantCategory(d.live, id, d.cls.cat[id])]}`;
		}
		const ownerKey = d.cls.owner[id];
		const title = ownerKey ? app.model.titles.get(ownerKey) : undefined;
		const confidence = d.cls.confidence[id];
		const owner = title
			? `${title.name}${title.titleId ? ` · ${title.titleId}` : ''}${confidence > 0 && confidence < 0.99 ? ` · ${Math.round(confidence * 100)}% match` : ''}`
			: null;
		return {
			name: tree.name[id],
			size: isFreed
				? 'Freed until the next rescan'
				: `${formatSize(size)} · ${formatShare(size, whole)}`,
			category,
			owner,
			note: app.note(id)
		};
	});
</script>

<aside class="flex min-h-0 flex-col border-l border-line" aria-label="Details and legend">
	<div class="flex h-[164px] shrink-0 flex-col gap-1 border-b border-line px-4 pt-3 pb-3">
		{#if details}
			<h2 class="truncate text-heading leading-tight font-bold tracking-[-0.02em]">
				{details.name}
			</h2>
			<p class="text-body leading-snug">{details.size}</p>
			<p class="truncate text-meta text-muted">{details.category}</p>
			{#if details.owner}
				<p class="truncate text-meta text-muted">{details.owner}</p>
			{/if}
			{#if details.note && details.note.lead}
				<p class="line-clamp-2 text-small leading-snug text-muted">
					<span class="font-bold text-fg">{details.note.lead}</span>
					{noteSentence(details.note).slice(details.note.lead.length + 1)}
				</p>
			{/if}
		{:else}
			<p class="text-meta text-muted">Nothing selected</p>
		{/if}
	</div>
	<Legend />
</aside>
