<script lang="ts">
	import { formatSize } from '../core';
	import { app, type Button } from '../lib/app.svelte';

	const hints = $derived.by((): [Button, string, string][] => {
		const view = app.views[app.tab];
		if (app.focus === 'sidebar')
			return [
				['cross', '×', 'Solo'],
				['circle', '○', 'Back'],
				['square', '□', 'Mark type'],
				['select', 'SELECT', 'Map'],
				['start', 'START', 'Menu']
			];
		return [
			['cross', '×', 'Open'],
			['circle', '○', view === 'marked' ? 'Map' : 'Up'],
			['triangle', '△', 'View'],
			['square', '□', view === 'marked' ? 'Unmark' : 'Mark'],
			['start', 'START', 'Menu']
		];
	});

	const status = $derived.by(() => {
		void app.version;
		const devices = app.model.devices.filter(
			(d) => app.device === 'all' || d.device === app.device
		);
		const free = devices.reduce((sum, d) => sum + d.free, 0);
		const isEstimated = devices.some((d) => d.isEstimated);
		const latest =
			devices
				.map((d) => d.scannedAt)
				.sort()
				.pop() ?? '';
		const date = new Date(latest).toLocaleDateString('en-GB', { day: 'numeric', month: 'short' });
		return { free: `${formatSize(free)} free${isEstimated ? ', estimated' : ''}`, date };
	});
</script>

<footer
	class="relative col-span-2 flex items-center justify-between border-t border-line px-6 text-meta"
>
	<div class="flex items-center gap-1">
		{#each hints as [btn, glyph, label] (btn)}
			<button
				class="flex h-[39px] items-center gap-1.5 pr-3 text-muted hover:text-fg"
				onclick={() => app.press(btn)}
			>
				<span class="font-bold text-fg">{glyph}</span>{label}
			</button>
		{/each}
	</div>
	<div class="flex items-baseline gap-4 whitespace-nowrap">
		{#if app.scanProgress !== null}
			<span class="text-muted">Scanning {Math.round(app.scanProgress * 100)}%</span>
		{:else}
			<span class="text-muted">Scanned {status.date}</span>
		{/if}
		<span>{status.free}</span>
	</div>
	{#if app.scanProgress !== null}
		<div
			class="absolute bottom-0 left-0 h-[3px] bg-brand"
			style="width: {app.scanProgress * 100}%"
			role="progressbar"
			aria-label="Scan progress"
			aria-valuenow={Math.round(app.scanProgress * 100)}
		></div>
	{/if}
</footer>
