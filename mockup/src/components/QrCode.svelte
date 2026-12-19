<script lang="ts">
	import qrcode from 'qrcode-generator';

	interface QrCodeProps {
		text: string;
	}

	let { text }: QrCodeProps = $props();

	const QUIET = 4;
	const PIXELS_PER_MODULE = 6;

	const code = $derived.by(() => {
		const qr = qrcode(0, 'M');
		qr.addData(text);
		qr.make();
		const count = qr.getModuleCount();
		const cells = Array.from({ length: count * count }, (_, i) => i).filter((i) =>
			qr.isDark(Math.floor(i / count), i % count)
		);
		return {
			side: count + QUIET * 2,
			path: cells
				.map((i) => `M${(i % count) + QUIET} ${Math.floor(i / count) + QUIET}h1v1h-1z`)
				.join('')
		};
	});
</script>

<svg
	width={code.side * PIXELS_PER_MODULE}
	height={code.side * PIXELS_PER_MODULE}
	viewBox="0 0 {code.side} {code.side}"
	shape-rendering="crispEdges"
	role="img"
	aria-label="QR code for {text}"
>
	<rect width={code.side} height={code.side} fill="#fff" />
	<path d={code.path} fill="#000" />
</svg>
