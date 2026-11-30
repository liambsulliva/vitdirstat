<script lang="ts">
	import { formatCount, formatSize } from '../core';
	import { app } from '../lib/app.svelte';
	import { formatDuration } from '../lib/fileops';
	import type { Overlay } from '../lib/app.svelte';
	import Conflict from './Conflict.svelte';
	import ModalProgress from './ModalProgress.svelte';
	import Panel from './Panel.svelte';

	const job = $derived(app.job);
	const isDelete = $derived(job?.op === 'delete');
	const share = $derived.by(() => {
		if (!job) return 0;
		if (isDelete) return job.totalFiles === 0 ? 1 : job.doneFiles / job.totalFiles;
		return job.totalBytes === 0 ? 1 : job.doneBytes / job.totalBytes;
	});
	const timing = $derived.by(() => {
		if (!job) return { left: '' };
		const elapsed = performance.now() - job.startedAt;
		return {
			left:
				share > 0.04 && share < 1 ? `${formatDuration((elapsed * (1 - share)) / share)} left` : ''
		};
	});
	// A name conflict is answered inside this modal, not in one of its own.
	const conflict = $derived.by(() => {
		const top = app.topOverlay();
		return top?.kind === 'conflict' ? (top as Extract<Overlay, { kind: 'conflict' }>) : null;
	});
	const detail = $derived.by(() => {
		if (!job || job.op === 'rename' || job.op === 'folder') return '';
		if (isDelete)
			return `${job.doneFiles.toLocaleString('en-US')} of ${formatCount(job.totalFiles, 'file', 'files')}`;
		return `${formatSize(job.doneBytes)} of ${formatSize(job.totalBytes)}`;
	});
</script>

{#if job}
	<Panel label={job.title} width={520} isDismissable={false}>
		{#if conflict}
			<Conflict overlay={conflict} />
		{:else}
			<div class="flex flex-col gap-1 px-6 pt-5 pb-3">
				<p class="truncate text-heading font-bold tracking-[-0.02em]">{job.title}…</p>
				{#if job.dest}<p class="truncate text-meta text-muted">To {job.dest}</p>{/if}
			</div>
			<div class="px-6 pb-4">
				<ModalProgress
					{share}
					line={app.jobFile() || 'Finishing'}
					detail={[`${Math.floor(share * 100)}%`, detail, timing.left].filter(Boolean).join(', ')}
				/>
			</div>
			<p class="border-t border-line px-6 py-3 text-meta text-muted">
				{#if job.isCancelled}
					Stopping after this file.
				{:else}
					<button class="hover:text-fg" onclick={() => app.cancelJob()}>
						<span class="font-bold text-fg">○</span> Stop
					</button>
				{/if}
			</p>
		{/if}
	</Panel>
{/if}
