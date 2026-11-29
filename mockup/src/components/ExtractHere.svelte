<script lang="ts">
	import { NO_NODE, formatSize, type NodeId } from '../core';
	import { app } from '../lib/app.svelte';
	import { stem } from '../lib/fileops';
	import Panel from './Panel.svelte';

	interface ExtractHereProps {
		target: NodeId;
	}

	let { target }: ExtractHereProps = $props();

	const tree = $derived(app.model.tree);
	const parent = $derived(tree.parent[target]);
	const folder = $derived(stem(tree.name[target]));
	const into = $derived.by(() => {
		const base = tree.path(parent);
		return base.endsWith(':') ? base + folder : `${base}/${folder}`;
	});
	const need = $derived(app.unpackedBytes(target));
	const device = $derived(app.model.device(tree.device[target])!);
	const isTaken = $derived(app.liveChild(parent, folder) !== NO_NODE);
	const isTooBig = $derived(need > device.free);
</script>

<Panel label="Extract here" width={560}>
	<h2 class="truncate border-b border-line px-6 py-4 text-heading font-bold tracking-[-0.02em]">
		Extract {tree.name[target]} here
	</h2>
	<dl class="grid grid-cols-[136px_1fr] gap-x-4 gap-y-2 px-6 py-4 text-meta">
		<dt class="text-muted">Into</dt>
		<dd class="break-words">{into}/</dd>
		<dt class="text-muted">Unpacked</dt>
		<dd>About {formatSize(need)}</dd>
		<dt class="text-muted">Free on {device.device}</dt>
		<dd>{formatSize(device.free)}</dd>
	</dl>
	<div class="flex flex-col gap-2 px-6 pb-4 text-meta">
		<p class="text-muted">A folder named after the archive keeps its files together.</p>
		{#if isTaken}
			<p>
				<span class="font-bold">{folder} is already here.</span> You choose what happens to it before
				anything is written.
			</p>
		{/if}
		{#if isTooBig}
			<p>
				<span class="font-bold">Not enough room.</span> It needs about {formatSize(need)}, and {device.device}
				has {formatSize(device.free)} free.
			</p>
		{/if}
	</div>
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		{#if !isTooBig}<span class="mr-4"><span class="font-bold text-fg">×</span> Extract</span>{/if}
		<span class="font-bold text-fg">○</span> Cancel
	</p>
</Panel>
