#!/bin/sh
# Draws every icon from one treemap of flat, square tiles on the app's dark
# background: the Vita's bubble icon (icon0.png), LiveArea gate
# (startup.png) and background (bg.png), and the mockup site's favicon and
# touch icon, which Vercel and browsers show. The icon has thin seams; the
# LiveArea art has wider gaps and margins. Raster images are drawn at four
# times their size and scaled down, with every edge on a whole pixel.
# Needs ImageMagick 7 (`magick`).
#
# Run from the repository root: sh tools/icons.sh
set -eu

root="$(cd "$(dirname "$0")/.." && pwd)"
sce_sys="$root/crates/vitdirstat/static/sce_sys"
site="$root/mockup/public"
out="$sce_sys/livearea/contents"
bg='#0f0f0f'
games='#81d7a5'
apps='#7baeff'
media='#e99af7'
cruft='#ffa581'
sys='#cea580'
saves='#f5cf77'

# tiles SIZE X Y GAP RADIUS: rounded-rectangle draw commands for the
# icon's treemap in a SIZE-pixel square at (X, Y), balanced so no colour
# takes over: Games over Apps on the left; Media, Cruft, then System beside
# Saves on the right.
tiles() {
	awk -v s="$1" -v x0="$2" -v y0="$3" -v g="$4" -v r="$5" \
		-v games="$games" -v apps="$apps" -v media="$media" -v cruft="$cruft" -v sys="$sys" -v saves="$saves" 'BEGIN {
		# x, y, w, h as shares of the square, then the colour.
		n = split("0 0 .54 .56 " games "|0 .56 .54 .44 " apps "|.54 0 .46 .42 " media "|.54 .42 .46 .3 " cruft \
			"|.54 .72 .26 .28 " sys "|.8 .72 .2 .28 " saves, t, "|")
		for (i = 1; i <= n; i++) {
			split(t[i], v, " ")
			# Half a gap comes off each inner edge, so every gap is even.
			l = x0 + v[1] * s + (v[1] > 0 ? g / 2 : 0)
			u = y0 + v[2] * s + (v[2] > 0 ? g / 2 : 0)
			rr = x0 + (v[1] + v[3]) * s - (v[1] + v[3] < 1 ? g / 2 : 0)
			b = y0 + (v[2] + v[4]) * s - (v[2] + v[4] < 1 ? g / 2 : 0)
			# Snap every edge to a whole pixel of the final image, so the
			# scale-down leaves no half-blended line along a tile.
			l = int(l / 4 + 0.5) * 4; u = int(u / 4 + 0.5) * 4
			rr = int(rr / 4 + 0.5) * 4; b = int(b / 4 + 0.5) * 4
			# ImageMagick draws nothing for a round rectangle of radius 0.
			if (r > 0)
				printf "-fill \047%s\047 -draw \"roundrectangle %d,%d %d,%d %d,%d\" ", v[5], l, u, rr - 1, b - 1, r, r
			else
				printf "-fill \047%s\047 -draw \"rectangle %d,%d %d,%d\" ", v[5], l, u, rr - 1, b - 1
		}
	}'
}

# draw WIDTH HEIGHT SQUARE X Y GAP RADIUS PATH, all at final size; the
# drawing happens at four times that.
draw() {
	w=$(($1 * 4)) h=$(($2 * 4)) s=$(($3 * 4)) x=$(($4 * 4)) y=$(($5 * 4)) g=$(($6 * 4)) r=$(($7 * 4))
	eval "magick -size ${w}x${h} 'xc:$bg' $(tiles "$s" "$x" "$y" "$g" "$r") \
		-filter Box -resize ${1}x${2}! -colors 64 PNG8:'$8'"
}

# The icon: a 100 px square with 14 px of space round it, clear of the
# bubble's round mask, and 3 px seams.
draw 128 128 100 14 14 3 0 "$sce_sys/icon0.png"
# The gate: a 90 px square in the middle of 280×158, so 34 px of space
# above and below it.
draw 280 158 90 95 34 4 0 "$out/startup.png"
# The background: a 220 px square on the right of 840×500, clear of the
# gate and the buttons on the left.
draw 840 500 220 560 140 10 0 "$out/bg.png"

# The site's icons: the bubble icon's layout as an SVG, so the favicon stays
# sharp at any size, plus PNGs for what can't read SVG.
{
	printf '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128">\n'
	printf '<rect width="128" height="128" fill="%s"/>\n' "$bg"
	# The same numbers as icon0 at four times, as `draw` passes them.
	tiles 400 56 56 12 0 | awk '{
		while (match($0, /-fill .[^ ]+. -draw "rectangle [0-9]+,[0-9]+ [0-9]+,[0-9]+"/)) {
			cmd = substr($0, RSTART, RLENGTH)
			$0 = substr($0, RSTART + RLENGTH)
			split(cmd, w, /[ ,"\047]+/)
			printf "<rect x=\"%d\" y=\"%d\" width=\"%d\" height=\"%d\" fill=\"%s\"/>\n", w[5] / 4, w[6] / 4, (w[7] - w[5] + 1) / 4, (w[8] - w[6] + 1) / 4, w[2]
		}
	}'
	printf '</svg>\n'
} >"$site/favicon.svg"
draw 32 32 26 3 3 1 0 "$site/favicon.png"
draw 180 180 140 20 20 4 0 "$site/apple-touch-icon.png"
