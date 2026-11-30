<script lang="ts">
	import { formatCount, formatSize, type NodeId } from '../core';
	import { app, type Overlay } from '../lib/app.svelte';
	import { keepBothName, type ConflictChoice } from '../lib/fileops';

	interface ConflictProps {
		overlay: Extract<Overlay, { kind: 'conflict' }>;
	}

	let { overlay }: ConflictProps = $props();

	const tree = $derived(app.model.tree);
	const item = $derived(app.conflictItem());
	const job = $derived(app.job);
	const replaceBlock = $derived(item ? app.replaceBlock(item) : null);
	const isLockedThere = $derived(
		!!item && !replaceBlock && app.isExpertMode && app.sourceNote(item.conflict).level !== 'caution'
	);
	const options = $derived.by((): { id: ConflictChoice; label: string; detail: string }[] => {
		if (!item) return [];
		const isDir = tree.isDir[item.conflict];
		const both = keepBothName(item.name, app.liveNames(tree.parent[item.conflict]));
		return [
			{
				id: 'replace',
				label: 'Replace',
				detail: replaceBlock
					? replaceBlock
					: isDir
						? 'Deletes the folder there and everything in it first.'
						: 'Deletes the file there, then writes this one.'
			},
			{ id: 'both', label: 'Keep both', detail: `Saves this one as ${both}.` },
			{ id: 'skip', label: 'Skip', detail: 'Leaves the one there and moves on.' }
		];
	});

	function describe(id: NodeId): [string, string][] {
		const sizes = app.modelSizes();
		const out: [string, string][] = [['Size', formatSize(sizes.value[id])]];
		if (tree.isDir[id]) out.push(['Holds', formatCount(sizes.files[id], 'file', 'files')]);
		const mtime = tree.mtime[id];
		out.push([
			'Modified',
			mtime
				? new Date(mtime).toLocaleString('en-GB', {
						day: 'numeric',
						month: 'short',
						year: 'numeric',
						hour: '2-digit',
						minute: '2-digit'
					})
				: 'Unknown'
		]);
		return out;
	}
</script>

<!-- Shown inside the progress modal while the job waits on a conflict. -->
{#if item && job}
	<div class="flex flex-col gap-1 px-6 pt-5 pb-3">
		<p class="truncate text-heading font-bold tracking-[-0.02em]">{item.name} is already there</p>
		<p class="truncate text-meta text-muted">
			The one in {job.dest} is {describe(item.conflict)[0][1]}, and this one is {describe(
				item.src
			)[0][1]}.
		</p>
	</div>
	<ul class="border-t border-line">
		{#each options as option, i (option.id)}
			{@const isOff = option.id === 'replace' && !!replaceBlock}
			<li>
				<button
					class="flex w-full flex-col px-6 py-2 text-left {overlay.index === i
						? 'bg-hover'
						: 'hover:bg-hover/50'}"
					aria-disabled={isOff}
					onclick={() => {
						if (isOff) return;
						overlay.index = i;
						app.resolveConflict(option.id, overlay.isForAll);
					}}
				>
					<span class="text-body {isOff ? 'text-muted' : ''}">{option.label}</span>
					<span class="truncate text-small text-muted">{option.detail}</span>
					{#if option.id === 'replace' && isLockedThere}
						<span class="text-small">{app.sourceNote(item.conflict).text}</span>
					{/if}
				</button>
			</li>
		{/each}
	</ul>
	<button
		class="flex items-center gap-3 border-t border-line px-6 py-3 text-left text-meta"
		aria-pressed={overlay.isForAll}
		onclick={() => (overlay.isForAll = !overlay.isForAll)}
	>
		<span class="flex size-[16px] shrink-0 items-center justify-center border border-line">
			{#if overlay.isForAll}<span class="size-[8px] bg-fg"></span>{/if}
		</span>
		<span>Do this for the rest</span>
	</button>
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<span class="font-bold text-fg">×</span> Choose
		<span class="ml-4 font-bold text-fg">□</span> For all
		<span class="ml-4 font-bold text-fg">○</span> Skip
	</p>
{/if}
