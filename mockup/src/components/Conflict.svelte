<script lang="ts">
	import { formatCount, formatSize, type NodeId } from '../core';
	import { app, type Overlay } from '../lib/app.svelte';
	import { keepBothName, type ConflictChoice } from '../lib/fileops';
	import Panel from './Panel.svelte';

	interface ConflictProps {
		overlay: Extract<Overlay, { kind: 'conflict' }>;
	}

	let { overlay }: ConflictProps = $props();

	const tree = $derived(app.model.tree);
	const item = $derived(app.conflictItem());
	const job = $derived(app.job);
	const left = $derived(app.conflictsLeft());
	const replaceBlock = $derived(item ? app.replaceBlock(item) : null);
	const isLockedThere = $derived(
		!!item && !replaceBlock && app.isExpertMode && app.sourceNote(item.conflict).level !== 'caution'
	);
	const sides = $derived<[string, NodeId][]>(
		item
			? [
					['Already there', item.conflict],
					['This one', item.src]
				]
			: []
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
						? 'Deletes the folder that is there, and everything in it, first.'
						: 'Deletes the file that is there, then writes this one.'
			},
			{ id: 'both', label: 'Keep both', detail: `Saves this one as ${both}.` },
			{ id: 'skip', label: 'Skip', detail: 'Leaves the one that is there and moves on.' }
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

{#if item && job}
	<Panel label="Name conflict" width={640} isDismissable={false}>
		<div class="flex flex-col gap-1 border-b border-line px-6 py-4">
			<h2 class="truncate text-heading font-bold tracking-[-0.02em]">
				{item.name} is already there
			</h2>
			<p class="truncate text-small text-muted">In {job.dest}</p>
		</div>
		<div class="grid grid-cols-2 border-b border-line">
			{#each sides as [heading, id], i (heading)}
				<div class="flex flex-col gap-1 px-6 py-3 {i === 1 ? 'border-l border-line' : ''}">
					<p class="text-meta font-bold">{heading}</p>
					<dl class="grid grid-cols-[80px_1fr] gap-x-3 gap-y-1 text-meta">
						{#each describe(id) as [label, value] (label)}
							<dt class="text-small text-muted">{label}</dt>
							<dd class="tabular-nums">{value}</dd>
						{/each}
					</dl>
				</div>
			{/each}
		</div>
		<ul>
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
						<span class="text-small leading-snug text-muted">{option.detail}</span>
						{#if option.id === 'replace' && isLockedThere}
							<span class="text-small">
								<span class="font-bold">Expert mode.</span>
								{app.sourceNote(item.conflict).text}
							</span>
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
			<span
				class="flex size-[18px] shrink-0 items-center justify-center border-2 {overlay.isForAll
					? 'border-fg bg-fg'
					: 'border-muted'}"
			>
				{#if overlay.isForAll}<span class="size-[6px] bg-bg"></span>{/if}
			</span>
			<span>
				Do this for all conflicts
				<span class="text-small text-muted">
					{left > 0 ? `${left} more in this ${job.op}` : 'No more found so far'}
				</span>
			</span>
		</button>
		<p class="border-t border-line px-6 py-3 text-meta text-muted">
			<span class="font-bold text-fg">×</span> Choose
			<span class="ml-4 font-bold text-fg">□</span> For all
			<span class="ml-4 font-bold text-fg">○</span> Skip
		</p>
	</Panel>
{/if}
