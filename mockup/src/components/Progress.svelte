<script lang="ts">
	import { formatCount, formatSize } from '../core';
	import { app } from '../lib/app.svelte';
	import { OP_VERB, formatDuration } from '../lib/fileops';
	import Panel from './Panel.svelte';

	const job = $derived(app.job);
	const isDelete = $derived(job?.op === 'delete');
	const share = $derived.by(() => {
		if (!job) return 0;
		if (isDelete) return job.totalFiles === 0 ? 1 : job.doneFiles / job.totalFiles;
		return job.totalBytes === 0 ? 1 : job.doneBytes / job.totalBytes;
	});
	const timing = $derived.by(() => {
		if (!job) return { speed: '', left: '' };
		const elapsed = performance.now() - job.startedAt;
		const left = share > 0.04 ? formatDuration((elapsed * (1 - share)) / share) : 'Working it out';
		const speed = elapsed > 0 ? `${formatSize((job.doneBytes / elapsed) * 1000)}/s` : '';
		return { speed, left };
	});
	const stats = $derived.by((): [string, string][] => {
		if (!job) return [];
		const items = `${Math.min(job.item + 1, job.items.length)} of ${formatCount(job.items.length, 'item', 'items')}`;
		const out: [string, string][] = [['Item', items]];
		if (isDelete)
			out.push([
				'Files',
				`${job.doneFiles.toLocaleString('en-US')} of ${job.totalFiles.toLocaleString('en-US')}`
			]);
		else {
			out.push(['Data', `${formatSize(job.doneBytes)} of ${formatSize(job.totalBytes)}`]);
			out.push(['Speed', timing.speed]);
		}
		out.push(['Time left', timing.left]);
		return out;
	});
</script>

{#if job}
	<Panel label={job.title} isFull isDismissable={false}>
		<div
			class="flex h-[64px] shrink-0 items-end justify-between gap-6 border-b border-line px-6 pb-3"
		>
			<h2 class="truncate text-title leading-none font-bold tracking-[-0.03em]">{job.title}</h2>
			{#if job.dest}
				<p class="shrink-0 truncate text-meta text-muted">
					{job.op === 'install' ? job.dest : `to ${job.dest}`}
				</p>
			{/if}
		</div>
		<div class="flex flex-1 flex-col gap-6 px-6 pt-8">
			<div class="flex flex-col gap-3">
				<p class="text-display leading-none font-bold tabular-nums">{Math.floor(share * 100)}%</p>
				<div
					class="h-[8px] bg-line"
					role="progressbar"
					aria-label="{OP_VERB[job.op].noun} progress"
					aria-valuenow={Math.floor(share * 100)}
				>
					<div class="h-full bg-fg" style="width: {share * 100}%"></div>
				</div>
			</div>
			<dl class="grid grid-cols-4 gap-4 text-meta">
				{#each stats as [label, value] (label)}
					<div class="flex flex-col gap-0.5">
						<dt class="text-small text-muted">{label}</dt>
						<dd class="tabular-nums">{value}</dd>
					</div>
				{/each}
			</dl>
			<div class="flex flex-col gap-0.5 border-t border-line pt-3">
				<p class="text-small text-muted">{job.op === 'install' ? 'Step' : 'Now'}</p>
				<p class="truncate text-meta">{app.jobFile() || 'Finishing'}</p>
			</div>
			<p class="mt-auto text-small text-muted">
				Keep the Vita on. If it switches off, VitDirStat finds the unfinished {OP_VERB[
					job.op
				].noun.toLowerCase()} in its journal at the next launch and offers to finish it.
			</p>
		</div>
		<p class="mt-4 shrink-0 border-t border-line px-6 py-3 text-meta text-muted">
			{#if job.isCancelled}
				Stopping after the file in hand.
			{:else}
				<button class="hover:text-fg" onclick={() => app.cancelJob()}>
					<span class="font-bold text-fg">○</span> Cancel
				</button>
			{/if}
		</p>
	</Panel>
{/if}
