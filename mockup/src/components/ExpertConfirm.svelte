<script lang="ts">
	import { app, type Overlay } from '../lib/app.svelte';
	import HoldBar from './HoldBar.svelte';
	import Panel from './Panel.svelte';

	interface ExpertConfirmProps {
		overlay: Extract<Overlay, { kind: 'expert' }>;
	}

	let { overlay }: ExpertConfirmProps = $props();
	const seconds = $derived((Math.max(3000, app.holdMs * 2) / 1000).toFixed(1));
</script>

<Panel label="Turn on Expert mode" isFull>
	<div class="flex h-[48px] shrink-0 items-end border-b border-line px-6 pb-3">
		<h2 class="text-title leading-none font-bold tracking-[-0.03em]">Turn on Expert mode</h2>
	</div>
	<p class="mt-auto max-w-[720px] px-6 pb-4 text-body leading-snug">
		Expert mode lets you move, rename and delete what VitDirStat locks, such as ux0:tai, id.dat,
		licences and app folders. A wrong change can stop plugins loading, make games ask for a licence
		or break bubbles on the home screen, and there's no undo.
	</p>
	<div class="flex shrink-0 flex-col gap-2 border-t border-line px-6 pt-3 pb-3">
		<button
			class="flex h-[48px] w-full items-center border-2 px-5 text-left text-body font-bold {overlay.index ===
			0
				? 'border-fg'
				: 'border-line'}"
			onpointerenter={() => (overlay.index = 0)}
			onclick={() => app.closeOverlay()}
		>
			Keep it off
		</button>
		<div role="presentation" onpointerenter={() => (overlay.index = 1)}>
			<HoldBar label="Hold × to turn on" detail="{seconds} s" isFocused={overlay.index === 1} />
		</div>
		<p class="text-meta text-muted">
			<span class="font-bold text-fg">↑ ↓</span> Choose
			<span class="ml-4 font-bold text-fg">×</span> OK
			<span class="ml-4 font-bold text-fg">○</span> Cancel
		</p>
	</div>
</Panel>
