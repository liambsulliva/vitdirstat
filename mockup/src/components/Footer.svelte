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
			...(view === 'map'
				? []
				: ([
						['l', 'L', 'Sort'],
						['r', 'R', 'Reverse']
					] as [Button, string, string][])),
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
		{#if app.isExpertMode}
			<span class="font-bold">Expert mode</span>
		{/if}
		{#if app.ftp}
			<button class="hover:text-muted" onclick={() => app.showFtp()}>
				<span class="font-bold">FTP</span>
				{app.ftp.address.replace('ftp://', '')}
			</button>
		{/if}
		{#if app.usb && app.usb.state !== 'failed'}
			<button class="hover:text-muted" onclick={() => app.showUsb()}>
				<span class="font-bold">USB</span>
				{app.usb.state === 'connected' ? app.usb.device : 'starting'}
			</button>
		{/if}
		{#if app.scanProgress !== null}
			<span class="text-muted">Scanning {Math.round(app.scanProgress * 100)}%</span>
		{:else if !app.ftp || app.views[app.tab] === 'map'}
			<span class="flex items-center gap-1.5 self-center text-muted">
				Scanned {status.date}
				<button
					class="flex size-[28px] items-center justify-center hover:text-fg"
					aria-label="Rescan"
					title="Rescan"
					onclick={() => app.rescan()}
				>
					<svg
						viewBox="0 0 24 24"
						class="size-[16px]"
						fill="none"
						stroke="currentColor"
						stroke-width="2"
						stroke-linecap="square"
						aria-hidden="true"
					>
						<path d="M20 12a8 8 0 1 1-2.34-5.66" />
						<path d="M20 4v5h-5" />
					</svg>
				</button>
			</span>
		{/if}
		<span>{status.free}</span>
	</div>
	{#if app.scanProgress !== null}
		<div
			class="absolute bottom-0 left-0 h-[3px] bg-fg"
			style="width: {app.scanProgress * 100}%"
			role="progressbar"
			aria-label="Scan progress"
			aria-valuenow={Math.round(app.scanProgress * 100)}
		></div>
	{/if}
</footer>
