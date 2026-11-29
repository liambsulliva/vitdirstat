<script lang="ts">
	import { app } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	interface FtpScreenProps {
		via: 'lan' | 'tailnet';
	}

	let { via }: FtpScreenProps = $props();

	const ftp = $derived(app.ftp);
	const title = $derived(via === 'lan' ? 'FTP server' : 'FTP over Tailnet');
	const network = $derived(via === 'lan' ? 'this Wi-Fi network' : 'your tailnet');
</script>

<Panel label={title} width={520}>
	{#if !ftp}
		<div class="flex flex-col gap-2 px-6 py-5">
			<h2 class="text-heading font-bold tracking-[-0.02em]">Connect to Wi-Fi first</h2>
			<p class="text-meta leading-snug text-muted">
				Wi-Fi is off, so the server didn't start. Turn it on in the system Settings under Network,
				then start FTP again.
			</p>
		</div>
	{:else}
		<div class="flex flex-col gap-4 px-6 py-5">
			<div class="flex items-baseline justify-between">
				<h2 class="text-heading font-bold tracking-[-0.02em]">{title}</h2>
				<p class="text-small text-muted">Running</p>
			</div>
			<div class="flex flex-col gap-0.5">
				<p class="text-small text-muted">Address</p>
				<p class="text-body font-bold break-all">{ftp.address}</p>
			</div>
			{#if ftp.pin}
				<div class="flex flex-col gap-1.5">
					<p class="text-small text-muted">PIN, as the password, with any user name</p>
					<div class="flex gap-2" aria-label="PIN {ftp.pin.split('').join(' ')}">
						{#each ftp.pin.split('') as digit, i (i)}
							<span
								class="flex h-[64px] w-[52px] items-center justify-center border border-line text-display leading-none font-bold tabular-nums"
								aria-hidden="true"
							>
								{digit}
							</span>
						{/each}
					</div>
				</div>
			{:else}
				<div class="flex flex-col gap-1 border border-line px-4 py-3">
					<p class="text-body font-bold">Open mode, no PIN</p>
					<p class="text-meta leading-snug">
						Anyone on {network} can read and change everything on the card. Turn on the PIN in Settings
						under FTP sign-in.
					</p>
				</div>
			{/if}
			{#if app.usb && app.usb.state !== 'failed'}
				<p class="text-meta leading-snug">
					{app.usb.device} is connected over USB, so FTP can't reach it until USB mode stops.
				</p>
			{/if}
			<p class="text-meta leading-snug text-muted">
				{via === 'tailnet'
					? 'Only devices on your tailnet can reach this address, from anywhere. '
					: ''}It keeps running while you use the rest of the app, and the Vita stays awake. Stop it
				from the Start menu.
			</p>
		</div>
	{/if}
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<button class="hover:text-fg" onclick={() => app.closeOverlay()}>
			<span class="font-bold text-fg">×</span> Done
		</button>
	</p>
</Panel>
