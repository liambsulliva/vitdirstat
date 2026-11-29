#!/bin/sh
# Makes the reference head.bin files in crates/vitdirstat-core/tests/headbin
# by running VitaCompanion's promote.c on the host. Needs a VitaCompanion
# checkout: run.sh /path/to/vitacompanion
set -eu
vc=${1:?usage: run.sh /path/to/vitacompanion}
here=$(cd "$(dirname "$0")" && pwd)
fixtures="$here/../../crates/vitdirstat-core/tests/headbin"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cc -std=c99 -w -I "$here/stub" -I "$vc/src" "$here/harness.c" "$vc/src/sha1.c" "$vc/src/promote_head_template.c" -o "$work/harness"
for sfo in "$fixtures"/*.sfo; do
    name=$(basename "$sfo" .sfo)
    mkdir -p "$work/$name/sce_sys"
    cp "$sfo" "$work/$name/sce_sys/param.sfo"
    if "$work/harness" "$work/$name" >"$work/$name.out"; then
        cp "$work/$name/sce_sys/package/head.bin" "$fixtures/$name.head.bin"
    else
        printf 'refused %s\n' "$(cat "$work/$name.out")" >"$fixtures/$name.refused"
    fi
done
