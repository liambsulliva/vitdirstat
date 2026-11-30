<script lang="ts">
	import { NO_NODE, formatSize } from '../core';
	import { app, type Overlay } from '../lib/app.svelte';
	import { stem } from '../lib/fileops';
	import ModalProgress from './ModalProgress.svelte';
	import Panel from './Panel.svelte';

	interface ExtractHereProps {
		overlay: Extract<Overlay, { kind: 'extract' }>;
	}

	let { overlay }: ExtractHereProps = $props();

	const tree = $derived(app.model.tree);
	const target = $derived(overlay.target);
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
	const job = $derived(app.job);
	const share = $derived(job && job.totalBytes > 0 ? job.doneBytes / job.totalBytes : 0);
</script>

<Panel label="Extract here" width={520} isDismissable={overlay.stage.state !== 'running'}>
	{#if overlay.stage.state === 'confirm'}
		<div class="flex flex-col gap-4 px-6 py-5">
			<h2 class="truncate text-heading font-bold tracking-[-0.02em]">
				Extract {tree.name[target]}
			</h2>
			<dl class="grid grid-cols-[120px_1fr] gap-x-4 gap-y-1.5 text-meta">
				<dt class="text-muted">Into</dt>
				<dd class="break-words">{into}/</dd>
				<dt class="text-muted">Unpacked</dt>
				<dd>About {formatSize(need)}</dd>
				<dt class="text-muted">Free on {device.device}</dt>
				<dd>{formatSize(device.free)}</dd>
			</dl>
			{#if isTaken}
				<button
					class="flex items-center justify-between border border-line px-4 py-2.5 text-meta"
					onclick={() => (overlay.choice = overlay.choice === 'both' ? 'replace' : 'both')}
				>
					<span class="text-muted">{folder} is already here</span>
					<span class="font-bold">
						&lt; {overlay.choice === 'both' ? 'Keep both' : 'Replace'} &gt;
					</span>
				</button>
			{/if}
			{#if isTooBig}
				<p class="text-meta">
					<span class="font-bold">Not enough room.</span>
					{device.device} has {formatSize(device.free)} free.
				</p>
			{/if}
		</div>
		<p class="border-t border-line px-6 py-3 text-meta text-muted">
			{#if !isTooBig}
				<button class="mr-4 hover:text-fg" onclick={() => app.runExtractHere(overlay)}>
					<span class="font-bold text-fg">×</span> Extract
				</button>
			{/if}
			<button class="hover:text-fg" onclick={() => app.closeOverlay()}>
				<span class="font-bold text-fg">○</span> Cancel
			</button>
		</p>
	{:else if overlay.stage.state === 'running'}
		<div class="flex flex-col gap-4 px-6 py-5">
			<h2 class="truncate text-heading font-bold tracking-[-0.02em]">
				Extracting {tree.name[target]}
			</h2>
			<ModalProgress
				{share}
				line={app.jobFile()}
				detail={job ? `${formatSize(job.doneBytes)} of ${formatSize(job.totalBytes)}` : ''}
			/>
		</div>
		<p class="border-t border-line px-6 py-3 text-meta text-muted">
			<button class="hover:text-fg" onclick={() => app.cancelJob()}>
				<span class="font-bold text-fg">○</span> Stop
			</button>
		</p>
	{:else}
		<div class="flex flex-col gap-1 px-6 py-5">
			<h2 class="truncate text-heading font-bold tracking-[-0.02em]">
				{tree.name[target]} didn't extract
			</h2>
			<p class="text-meta text-muted">{overlay.stage.reason}</p>
		</div>
		<p class="border-t border-line px-6 py-3 text-meta text-muted">
			<button class="hover:text-fg" onclick={() => app.closeOverlay()}>
				<span class="font-bold text-fg">×</span> Done
			</button>
		</p>
	{/if}
</Panel>
