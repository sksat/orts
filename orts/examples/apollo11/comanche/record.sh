#!/bin/sh
# Assembles Comanche 055 from the source, flies it with fly.c and writes what its
# autopilot did to the CSV files here, which the tests of autopilot.rs read.
#   ./record.sh DIRECTORY   (for the sources and what is built of them)
# Needs git, make and a C compiler. yaYUL and yaAGC are under the GPL.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1"
cd "$1"
if [ ! -d virtualagc ]; then
  git clone --quiet --filter=blob:none --no-checkout https://github.com/virtualagc/virtualagc
  git -C virtualagc sparse-checkout set --no-cone /yaAGC/ /yaYUL/ /Comanche055/
fi
git -C virtualagc checkout --quiet 2ba18ff809876647c7bbd7c19e28db9988c84da9
cc=${CC:-cc}
$cc -O2 -w -DNVER='""' -o yaYUL virtualagc/yaYUL/*.c -lm
(cd virtualagc/Comanche055 && ../../yaYUL MAIN.agc > ../../listing.txt)
# Every word as in Comanche055.binsource, the octal listing of the rope that flew.
echo "2ba31de9291cd10fb351a64d261bae8514a1cb75b4651bfa6a135dfa821a2d79  virtualagc/Comanche055/MAIN.agc.bin" | sha256sum --check --quiet
agc=virtualagc/yaAGC
$cc -O2 -w -DNVER='""' -DINSTALLDIR='""' -I"$agc" -o fly "$here/fly.c" \
  "$agc/agc_engine.c" "$agc/agc_engine_init.c" "$agc/agc_utilities.c" "$agc/rfopen.c" -lm

fly() { # name, and the arguments of fly.c from the second on
  name=$1; shift
  ./fly virtualagc/Comanche055/MAIN.agc.bin "$@" > "$name.csv"
  mv "$name.csv" "$here/$name.csv"
}
at="45.11 90.21 359.84"          # where the first slow roll started
moments="76830 720000"           # [kg m2], of both spacecraft together
all=11111 two=11001              # roll by A and C; quads A B C D, or A and D
fly on   on   0.5 $all $at 0.15 -0.10 0.08 $moments 0 0 30
fly hold hold 0.5 $all $at 0.03 0.06 -0.10 $moments 0 0 60
fly wide hold 10 $two $at 0.30 0.35 -0.45 $moments 0 0 60
fly roll roll 10 $two $at 0 0 0 $moments 0.3 0 60
fly late roll 10 $two $at 0 0 0 $moments 0.3 20 90
