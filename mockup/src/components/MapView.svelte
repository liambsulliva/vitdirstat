<script lang="ts">
	import { untrack } from 'svelte';
	import { app } from '../lib/app.svelte';
	import { formatSize } from '../core';
	import { TOKENS, buildPalette } from '../lib/palette';
	import { buildFrame, drawMap, makeHatch, type Cursor, type Frame } from '../lib/render';

	interface MapViewProps {
		scale: number;
	}

	let { scale }: MapViewProps = $props();

	const W = 700;
	const H = 456;
	const ZOOM_MS = 200;
	const SELECT_MS = 150;

	let base: HTMLCanvasElement;
	let overlay: HTMLCanvasElement;
	let frameCount = $state(0);
	let isZooming = $state(false);
	let frame: Frame | null = null;
	const pixel = $derived(Math.max(1, Math.min(4, scale * (window.devicePixelRatio || 1))));

	function ease(t: number): number {
		// cubic-bezier(0.22, 1, 0.36, 1), solved for x with a few Newton steps.
		const bx = (u: number) => 3 * (1 - u) ** 2 * u * 0.22 + 3 * (1 - u) * u * u * 0.36 + u ** 3;
		const by = (u: number) => 3 * (1 - u) ** 2 * u + 3 * (1 - u) * u * u + u ** 3;
		let u = t;
		for (let i = 0; i < 6; i++) {
			const dx = (bx(u + 1e-4) - bx(u)) / 1e-4;
			if (dx === 0) break;
			u -= (bx(u) - t) / dx;
			u = Math.min(1, Math.max(0, u));
		}
		return by(u);
	}

	function render(f: Frame) {
		const ctx = base.getContext('2d');
		if (!ctx) return;
		const d = app.data;
		const tokens = TOKENS[app.theme];
		ctx.setTransform(pixel, 0, 0, pixel, 0, 0);
		drawMap(ctx, f, {
			tree: d.tree,
			sizes: d.sizes,
			cat: d.cls.cat,
			sub: d.cls.sub,
			palette: buildPalette(app.theme, app.highlight),
			tokens,
			isFreed: (id) => app.isFreed(id),
			hatch: makeHatch(ctx, tokens, pixel)
		});
	}

	function snapZoom(
		old: HTMLCanvasElement,
		from: { x: number; y: number; w: number; h: number },
		f: Frame
	) {
		const ctx = base.getContext('2d');
		if (!ctx) return;
		isZooming = true;
		const start = performance.now();
		const step = () => {
			const t = Math.min(1, (performance.now() - start) / ZOOM_MS);
			const e = ease(t);
			const w = from.w + (W - from.w) * e;
			const h = from.h + (H - from.h) * e;
			const x = from.x * (1 - e);
			const y = from.y * (1 - e);
			const sx = w / from.w;
			const sy = h / from.h;
			ctx.setTransform(pixel, 0, 0, pixel, 0, 0);
			ctx.fillStyle = TOKENS[app.theme].bg;
			ctx.fillRect(0, 0, W, H);
			ctx.setTransform(
				pixel * sx,
				0,
				0,
				pixel * sy,
				pixel * (x - from.x * sx),
				pixel * (y - from.y * sy)
			);
			ctx.drawImage(old, 0, 0, W, H);
			if (t < 1) requestAnimationFrame(step);
			else {
				render(f);
				isZooming = false;
			}
		};
		requestAnimationFrame(step);
	}

	$effect(() => {
		const d = app.data;
		const root = app.nav().root;
		void app.version;
		void app.theme;
		void app.highlight;
		void pixel;
		untrack(() => {
			const zoom = app.zoom;
			app.zoom = null;
			let old: HTMLCanvasElement | null = null;
			if (zoom && base.width > 0 && performance.now() - zoom.at < 150) {
				old = document.createElement('canvas');
				old.width = base.width;
				old.height = base.height;
				old.getContext('2d')?.drawImage(base, 0, 0);
			}
			const w = Math.round(W * pixel);
			const h = Math.round(H * pixel);
			if (base.width !== w) base.width = overlay.width = w;
			if (base.height !== h) base.height = overlay.height = h;
			frame = buildFrame(d.tree, d.sizes, root, W, H, d.cache);
			if (old && zoom) snapZoom(old, zoom, frame);
			else render(frame);
			app.setFrame(frame);
			frameCount++;
		});
	});

	const heading = $derived.by(() => {
		void app.version;
		const d = app.data;
		const root = app.nav().root;
		return {
			title: root === d.root ? (app.device === 'all' ? 'All' : app.device) : d.tree.name[root],
			size: formatSize(d.sizes.value[root])
		};
	});

	let shown: { x: number; y: number; w: number; h: number } | null = null;
	let selectAnim = 0;

	function drawOverlay(
		target: { x: number; y: number; w: number; h: number } | null,
		marked: Set<number>
	) {
		const ctx = overlay.getContext('2d');
		const f = frame;
		if (!ctx || !f) return;
		const tokens = TOKENS[app.theme];
		ctx.setTransform(pixel, 0, 0, pixel, 0, 0);
		ctx.clearRect(0, 0, W, H);
		if (isZooming) return;
		ctx.fillStyle = tokens.fg;
		for (const i of f.top) {
			const t = f.tiles[i];
			if (t.small || !marked.has(t.node) || t.w < 12 || t.h < 12) continue;
			ctx.fillRect(t.x + t.w - 10, t.y + 2, 8, 8);
			ctx.fillStyle = tokens.bg;
			ctx.fillRect(t.x + t.w - 8, t.y + 4, 4, 4);
			ctx.fillStyle = tokens.fg;
		}
		if (!target) return;
		ctx.strokeStyle = tokens.fg;
		ctx.lineWidth = 2;
		if (target.w >= 8 && target.h >= 8)
			ctx.strokeRect(target.x + 3, target.y + 3, target.w - 6, target.h - 6);
		else
			ctx.strokeRect(
				target.x + 1,
				target.y + 1,
				Math.max(1, target.w - 2),
				Math.max(1, target.h - 2)
			);
	}

	$effect(() => {
		void frameCount;
		void app.theme;
		void isZooming;
		const sel = app.nav().sel;
		const marked = new Set(app.marks[app.tab]);
		untrack(() => {
			const f = frame;
			const i = f ? f.top.find((k) => f.tiles[k].node === sel) : undefined;
			const t = f && i !== undefined ? f.tiles[i] : null;
			const target = t ? { x: t.x, y: t.y, w: t.w, h: t.h } : null;
			cancelAnimationFrame(selectAnim);
			const from = shown;
			if (!target || !from || !app.isMotionOn || isZooming) {
				shown = target;
				drawOverlay(target, marked);
				return;
			}
			const start = performance.now();
			const step = () => {
				const k = ease(Math.min(1, (performance.now() - start) / SELECT_MS));
				shown = {
					x: from.x + (target.x - from.x) * k,
					y: from.y + (target.y - from.y) * k,
					w: from.w + (target.w - from.w) * k,
					h: from.h + (target.h - from.h) * k
				};
				drawOverlay(shown, marked);
				if (k < 1) selectAnim = requestAnimationFrame(step);
			};
			step();
		});
	});

	// Front touch and mouse: tap selects, tap again goes in, long-press opens the menu,
	// pinch out goes in, pinch in or a two-finger tap goes up.
	const pointers = new Map<number, Cursor>();
	let gesture: 'none' | 'tap' | 'pinch' | 'done' = 'none';
	let tapStart: Cursor = { x: 0, y: 0 };
	let pinchStart = 0;
	let pinchAt = 0;
	let hasPinchMoved = false;
	let longPress: ReturnType<typeof setTimeout> | undefined;

	function toMap(e: PointerEvent | MouseEvent): Cursor {
		const r = overlay.getBoundingClientRect();
		return {
			x: Math.floor(((e.clientX - r.left) / r.width) * W),
			y: Math.floor(((e.clientY - r.top) / r.height) * H)
		};
	}

	function hitAt(p: Cursor): number {
		const f = frame;
		if (!f || p.x < 0 || p.y < 0 || p.x >= W || p.y >= H) return -1;
		return f.hit[p.y * W + p.x];
	}

	function spread(): number {
		const [a, b] = [...pointers.values()];
		return Math.hypot(a.x - b.x, a.y - b.y);
	}

	function handlePointerDown(e: PointerEvent) {
		if (e.pointerType === 'mouse' && e.button !== 0) return;
		overlay.setPointerCapture(e.pointerId);
		const p = toMap(e);
		pointers.set(e.pointerId, p);
		if (pointers.size === 1) {
			gesture = 'tap';
			tapStart = p;
			longPress = setTimeout(() => {
				if (gesture !== 'tap') return;
				gesture = 'done';
				const i = hitAt(tapStart);
				if (i >= 0) app.selectTile(i, tapStart);
				app.openMenu();
			}, 500);
		} else if (pointers.size === 2) {
			clearTimeout(longPress);
			gesture = 'pinch';
			pinchStart = spread();
			pinchAt = performance.now();
			hasPinchMoved = false;
		}
	}

	function handlePointerMove(e: PointerEvent) {
		if (!pointers.has(e.pointerId)) return;
		const p = toMap(e);
		pointers.set(e.pointerId, p);
		if (gesture === 'tap' && Math.hypot(p.x - tapStart.x, p.y - tapStart.y) > 8) {
			gesture = 'none';
			clearTimeout(longPress);
		}
		if (gesture !== 'pinch' || pointers.size < 2 || pinchStart === 0) return;
		const ratio = spread() / pinchStart;
		if (Math.abs(ratio - 1) > 0.08) hasPinchMoved = true;
		if (ratio > 1.35) {
			const [a, b] = [...pointers.values()];
			const i = hitAt({ x: Math.floor((a.x + b.x) / 2), y: Math.floor((a.y + b.y) / 2) });
			if (i >= 0) app.selectTile(i);
			app.enterSelected();
			gesture = 'done';
		} else if (ratio < 0.74) {
			app.up();
			gesture = 'done';
		}
	}

	function handlePointerUp(e: PointerEvent) {
		if (!pointers.has(e.pointerId)) return;
		clearTimeout(longPress);
		if (gesture === 'tap' && pointers.size === 1) app.tapTile(hitAt(tapStart), tapStart);
		if (gesture === 'pinch' && !hasPinchMoved && performance.now() - pinchAt < 400) {
			app.up();
			gesture = 'done';
		}
		pointers.delete(e.pointerId);
		if (pointers.size === 0) gesture = 'none';
	}

	function handleContextMenu(e: MouseEvent) {
		e.preventDefault();
		if (gesture === 'done') return;
		const p = toMap(e);
		const i = hitAt(p);
		if (i >= 0) app.selectTile(i, p);
		app.openMenu();
	}
</script>

<div class="relative h-[456px] w-[700px]">
	<p
		class="pointer-events-none absolute top-0 left-0 z-10 flex max-w-full items-baseline gap-1.5 px-6 pt-3 text-meta"
	>
		<span class="truncate font-bold">{heading.title}</span>
		<span class="shrink-0 text-muted">{heading.size}</span>
	</p>
	<canvas bind:this={base} class="absolute inset-0 h-[456px] w-[700px]" aria-hidden="true"></canvas>
	<canvas
		bind:this={overlay}
		class="absolute inset-0 h-[456px] w-[700px] touch-none"
		aria-label="Treemap"
		onpointerdown={handlePointerDown}
		onpointermove={handlePointerMove}
		onpointerup={handlePointerUp}
		onpointercancel={handlePointerUp}
		oncontextmenu={handleContextMenu}
	></canvas>
</div>
