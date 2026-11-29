<script lang="ts">
	import { app } from '../lib/app.svelte';
	import Panel from './Panel.svelte';

	const usb = $derived(app.usb);
	// One line that each step replaces as it finishes.
	const line = $derived.by(() => {
		if (!usb) return null;
		if (usb.state === 'connected') return { text: 'USB connected!', reason: '' };
		const failed = usb.steps.find((s) => s.state === 'failed');
		if (failed) return { text: `${failed.text} failed`, reason: failed.reason ?? '' };
		const done = usb.steps.filter((s) => s.state === 'done');
		return { text: done.at(-1)?.text ?? 'USB mode started', reason: '' };
	});
</script>

<Panel label="USB mode" width={520}>
	{#if line}
		<div class="flex flex-col gap-1 px-6 py-5" aria-live="polite">
			<p class="text-heading font-bold tracking-[-0.02em]">{line.text}</p>
			{#if line.reason}
				<p class="text-meta text-muted">{line.reason}</p>
			{/if}
		</div>
	{/if}
	<p class="border-t border-line px-6 py-3 text-meta text-muted">
		<button class="hover:text-fg" onclick={() => app.dismissUsb()}>
			<span class="font-bold text-fg">×</span> Done
		</button>
	</p>
</Panel>
