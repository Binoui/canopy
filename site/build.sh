#!/usr/bin/env bash
set -euo pipefail

usage() {
	echo "usage: bash site/build.sh [--preview OUT.html [--page index.html|privacy.html]]" >&2
	exit 2
}

preview=""
page="index.html"
while [ $# -gt 0 ]; do
	case "$1" in
		--preview)
			[ $# -ge 2 ] || usage
			preview="$2"
			shift 2
			;;
		--page)
			[ $# -ge 2 ] || usage
			page="$2"
			shift 2
			;;
		*) usage ;;
	esac
done

case "$page" in
	index.html | privacy.html) ;;
	*) usage ;;
esac

site="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(dirname "$site")"
dist="$site/dist"

rm -rf "$dist"
mkdir -p "$dist/fonts" "$dist/shots"
cp "$site/index.html" "$site/privacy.html" "$site/style.css" "$site/site.js" "$dist/"
cp "$repo/assets/logo/canopy.svg" "$dist/canopy.svg"
cp "$repo/assets/fonts/InterVariable.ttf" "$dist/fonts/InterVariable.ttf"
cp "$repo/assets/fonts/LICENSE.txt" "$dist/fonts/LICENSE.txt"
cp "$repo"/docs/assets/shots/session-{tab,map,split}.png "$dist/shots/"

local_refs() {
	{
		grep -oE '(href|src|srcset)="[^"]*"' "$1" | sed -E 's/^[a-z]+="(.*)"$/\1/'
		grep -oE 'url\("?[^")]*"?\)' "$dist/style.css" | sed -E 's/^url\("?([^")]*)"?\)$/\1/'
	} | grep -vE '^(https?:|mailto:|data:|#|$)' | sed -E 's/[?#].*$//' | sort -u
}

broken=0
checked=0
for html in index.html privacy.html; do
	while IFS= read -r ref; do
		checked=$((checked + 1))
		if [ ! -f "$dist/$ref" ]; then
			echo "broken: $html -> $ref" >&2
			broken=$((broken + 1))
		fi
	done < <(local_refs "$dist/$html")
	while IFS= read -r anchor; do
		target="${anchor%%#*}"
		id="${anchor#*#}"
		file="$dist/${target:-$html}"
		checked=$((checked + 1))
		if [ ! -f "$file" ] || ! grep -q "id=\"$id\"" "$file"; then
			echo "broken anchor: $html -> $anchor" >&2
			broken=$((broken + 1))
		fi
	done < <(grep -oE 'href="([a-z]+\.html)?#[^"]+"' "$dist/$html" | sed -E 's/^href="(.*)"$/\1/' | sort -u)
done

if [ "$broken" -gt 0 ]; then
	echo "build failed: $broken broken local links" >&2
	exit 1
fi
echo "built $dist: $(find "$dist" -type f | wc -l) files, $checked local links resolve"

if [ -n "$preview" ]; then
	mkdir -p "$(dirname "$preview")"
	rewrite_html() {
		sed -E "s#(href|src|srcset)=\"([A-Za-z0-9_][^\":]*)\"#\1=\"$dist/\2\"#g"
	}
	rewrite_css() {
		sed -E "s#url\(\"([A-Za-z0-9_][^\":]*)\"\)#url(\"$dist/\1\")#g"
	}
	{
		while IFS= read -r line; do
			case "$line" in
				*'<link rel="stylesheet" href="style.css">'*)
					echo "<style>"
					rewrite_css < "$dist/style.css"
					echo "</style>"
					;;
				*'<link rel="preload"'*) ;;
				*'<script src="site.js"></script>'*)
					echo "<script>"
					cat "$dist/site.js"
					echo "</script>"
					;;
				*) printf '%s\n' "$line" | rewrite_html ;;
			esac
		done < "$dist/$page"
	} > "$preview"
	echo "preview $preview from $page"
fi
