#!/bin/sh
# Writes data/<machine>/files.txt for the browser version: the images in each
# machine's DISK, TAPE, SLOT and HDD folders, which the page offers in its media panels
# (web servers do not always list folders). Run it after adding or removing images:
#   sh packaging/web/list_media.sh dist/web/data
# A media.toml with its own lists (disk / tape / slot / hdd) takes precedence.
set -eu
data=${1:-dist/web/data}
for m in "$data"/*/; do
    [ -d "$m" ] || continue
    list=""
    for f in DISK TAPE SLOT HDD; do
        [ -d "$m$f" ] || continue
        for x in "$m$f"/*; do
            [ -f "$x" ] || continue
            list="$list$f/$(basename "$x")
"
        done
    done
    if [ -n "$list" ]; then
        printf '%s' "$list" > "${m}files.txt"
        echo "${m}files.txt: $(printf '%s' "$list" | wc -l | tr -d ' ') files"
    elif [ -f "${m}files.txt" ]; then
        rm -f "${m}files.txt"
    fi
done
