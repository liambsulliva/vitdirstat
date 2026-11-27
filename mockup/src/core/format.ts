const UNITS = ['B', 'KB', 'MB', 'GB', 'TB'];

/** Binary units with the Vita's labels: 2.41 GB, 41.2 GB, 312 MB. */
export function formatSize(bytes: number): string {
	if (bytes < 1024) return `${Math.round(bytes)} B`;
	let value = bytes;
	let unit = 0;
	while (value >= 1024 && unit < UNITS.length - 1) {
		value /= 1024;
		unit++;
	}
	const digits = value < 10 ? 2 : value < 100 ? 1 : 0;
	return `${value.toFixed(digits)} ${UNITS[unit]}`;
}

export function formatShare(part: number, whole: number): string {
	if (whole <= 0) return '0%';
	const pct = (part / whole) * 100;
	if (pct > 0 && pct < 0.1) return '<0.1%';
	return `${pct.toFixed(pct < 10 ? 1 : 0)}%`;
}

export function formatCount(n: number, one: string, many: string): string {
	return `${n.toLocaleString('en-US')} ${n === 1 ? one : many}`;
}
