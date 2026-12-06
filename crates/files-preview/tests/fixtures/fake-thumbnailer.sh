#!/bin/sh
# A stand-in for an installed thumbnailer (ticket 331): called as
# `fake-thumbnailer.sh <input> <output> <size>`, it writes a 64 x 48 red PNG
# where it is told, whatever the input, as heif-thumbnailer would.
cp "$(dirname "$0")/red-64x48.png" "$2"
