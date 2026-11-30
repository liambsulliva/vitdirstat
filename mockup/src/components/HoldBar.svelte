<script lang="ts">
	import { app } from '../lib/app.svelte';

	interface HoldBarProps {
		label: string;
		detail: string;
		isFocused: boolean;
	}

	let { label, detail, isFocused }: HoldBarProps = $props();
</script>

<button
	class="relative flex h-[56px] w-full touch-none items-center justify-between overflow-hidden border border-line px-5 text-left text-body font-bold {isFocused
		? 'bg-hover/40'
		: ''}"
	onpointerdown={(e) => {
		(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
		app.startHold();
	}}
	onpointerup={() => app.cancelHold()}
	onpointercancel={() => app.cancelHold()}
	oncontextmenu={(e) => e.preventDefault()}
>
	<span class="absolute inset-y-0 left-0 bg-hover" style="width: {app.hold * 100}%"></span>
	<span class="relative">{label}</span>
	<span class="relative text-meta font-normal text-muted tabular-nums">{detail}</span>
</button>
