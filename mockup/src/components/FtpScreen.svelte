<script lang="ts">
	import { app } from '../lib/app.svelte';
	import Panel from './Panel.svelte';
	import { fit } from '../lib/fit';

	interface FtpScreenProps {
		via: 'lan' | 'tailnet';
	}

	let { via }: FtpScreenProps = $props();

	const ftp = $derived(app.ftp);
	const title = $derived(via === 'lan' ? 'FTP server' : 'FTP over Tailnet');
	const network = $derived(via === 'lan' ? 'this Wi-Fi network' : 'your tailnet');
	const usbDevice = $derived(app.usb && app.usb.state !== 'failed' ? app.usb.device : null);
</script>

<Panel label={title} width={520}>
	{#if !ftp}
		<h2 class="px-6 py-4 text-heading font-bold tracking-[-0.02em]">Connect to Wi-Fi first</h2>
	{:else}
		<div class="flex flex-col gap-4 px-6 py-4">
			<div class="flex flex-col gap-3">
				<h2 class="text-heading font-bold tracking-[-0.02em]">{title}</h2>
				<p class="truncate text-body font-bold">{ftp.address}</p>
			</div>
			{#if ftp.pin}
				<div class="flex flex-col gap-1.5">
					<p class="text-small text-muted">PIN, as the password, with any username</p>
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
					<p class="text-meta leading-snug">Anyone on {network} can change the card.</p>
				</div>
			{/if}
			{#if usbDevice}
				<p class="truncate text-meta" use:fit>
					{usbDevice} is connected over USB, so FTP can't reach it.
				</p>
			{/if}
		</div>
	{/if}
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<button class="hover:text-fg" onclick={() => app.closeOverlay()}>
			<span class="font-bold text-fg">×</span> Done
		</button>
	</p>
</Panel>
