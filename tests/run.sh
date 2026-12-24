#!/bin/sh
# invidio's tests, to be run on FreeTNU as root:   sh tests/run.sh [INVIDIO]
#
# 1. `invidio drivers --tsv` for every sample of tests/proc (copies of
#    /proc/driver/gpu) is compared with tests/expected/NAME.tsv
# 2. setup, check and the configuration file, in a scratch directory
#
# Nothing on the running system is changed. Exit status 1 if a test failed.
here=$(dirname "$0")
inv=${1:-/usr/bin/invidio}
tmp=/tmp/invidio-test
failed=0
rm -rf $tmp
mkdir -p $tmp/out $tmp/root

ok() { echo "ok      $1"; }
bad() { echo "FAILED  $1"; failed=1; }
# status WANTED NAME COMMAND...: runs the command, compares its exit status
# ($@ without quotes: tsh joins "$@" into one word; no argument has spaces)
status() {
    want=$1; name=$2; shift; shift
    $@ > $tmp/log 2>&1
    got=$?
    if [ "$got" = "$want" ]; then ok "$name"; else bad "$name: exit status $got, expected $want"; cat $tmp/log; fi
}
# says TEXT NAME: the last command printed TEXT
says() { if grep -q -e "$1" $tmp/log; then ok "$2"; else bad "$2: no '$1' in:"; cat $tmp/log; fi; }
# conf LINE NAME: the scratch system's invidio.conf has this line
conf() { if grep -q -x -e "$1" $tmp/root/etc/invidio.conf; then ok "$2"; else bad "$2: no line '$1' in:"; cat $tmp/root/etc/invidio.conf; fi; }

for f in $here/proc/*.txt; do
    n=$(basename $f .txt)
    $inv drivers --tsv --proc-file $f > $tmp/out/$n.tsv
    if cmp $here/expected/$n.tsv $tmp/out/$n.tsv; then ok "drivers $n"; else bad "drivers $n"; diff $here/expected/$n.tsv $tmp/out/$n.tsv; fi
done

laptop=$here/proc/laptop-optimus.txt
future=$here/proc/future-nouveau.txt
new="$inv setup -y --no-packages --root $tmp/root"
for id in nvidia nvidia-open nouveau i915 xe; do
    status 1 "$id is refused on the laptop" $new --driver $id --proc-file $laptop
done
status 1 "amdgpu is refused on the laptop" $new --driver amdgpu --proc-file $laptop
says "no GPU of this machine uses it" "  with the reason"
status 1 "an unknown driver is refused" $new --driver vesa --proc-file $laptop
if [ -e $tmp/root/etc ]; then bad "refused drivers write nothing"; else ok "refused drivers write nothing"; fi
status 1 "check fails on another machine's driver" $inv setup --dry-run --driver nouveau --proc-file $here/proc/amd-desktop.txt

status 0 "software with the discrete GPU off" $new --driver software --dgpu off --proc-file $laptop
conf driver=software "  driver= is written"
conf dgpu=off "  dgpu= is written"
echo "brightness=40%" >> $tmp/root/etc/invidio.conf
status 0 "setup again, without --dgpu" $new --driver software --proc-file $laptop
conf dgpu=off "  dgpu= is kept"
conf brightness=40% "  brightness= is kept"
status 0 "NVIDIA's driver for the second GPU" $new --driver nvidia-open --dgpu on --proc-file $here/proc/optimus-nvidia.txt
conf driver=software "  driver= is that of the display's"
says "nvidia-run" "  and it is said how to use it"
status 0 "a machine without a second GPU" $new --driver software --dgpu off --proc-file $here/proc/qemu-vga.txt
if grep -q "^dgpu=" $tmp/root/etc/invidio.conf; then bad "  dgpu= is left out"; else ok "  dgpu= is left out"; fi
grep boot_display=1 $laptop > $tmp/fixed.txt # (there is no sed in the minimal edition)
echo 'gpu: 01:00.0 vendor=nvidia id=10de:25a2 family="Ampere" gen=0 boot_display=0 power=? driver=none' >> $tmp/fixed.txt
status 0 "a discrete GPU without power management" $new --driver software --dgpu off --proc-file $tmp/fixed.txt
if grep -q "^dgpu=" $tmp/root/etc/invidio.conf; then bad "  dgpu= is left out"; else ok "  dgpu= is left out"; fi
if [ "$(ls $tmp/root/etc)" = invidio.conf ]; then ok "no temporary files are left"; else bad "no temporary files are left"; ls -l $tmp/root/etc; fi

status 1 "nouveau cannot run with the GPU off" $new --driver nouveau --dgpu off --proc-file $future
status 0 "a new kernel driver can be chosen" $new --driver nouveau --dgpu on --proc-file $future
conf driver=nouveau "  driver= is written"
status 0 "check: usable with that kernel" $inv check --root $tmp/root --proc-file $future
status 1 "check: not usable with today's" $inv check --root $tmp/root --proc-file $laptop
says "no nouveau driver image" "  with the reason"
status 1 "check: not usable on other hardware" $inv check --root $tmp/root --proc-file $here/proc/qemu-vga.txt

cp $tmp/root/etc/invidio.conf $tmp/before
status 0 "--dry-run" $inv setup --dry-run --no-packages --driver software --root $tmp/root --proc-file $laptop
if cmp $tmp/before $tmp/root/etc/invidio.conf; then ok "  changes nothing"; else bad "  changes nothing"; fi
status 1 "no confirmation, no change" $inv setup --no-packages --driver software --root $tmp/root --proc-file $laptop < /dev/null
if cmp $tmp/before $tmp/root/etc/invidio.conf; then ok "  changes nothing"; else bad "  changes nothing"; fi
status 1 "packages need a FreeTNU system in --root" $inv setup -y --driver software --root $tmp/root --proc-file $laptop
mkdir $tmp/linked
ln -s /etc $tmp/linked/etc
status 1 "a link out of --root is refused" $inv setup -y --no-packages --driver software --root $tmp/linked --proc-file $laptop

status 2 "samples cannot set up the running system" $inv setup -y --driver software --proc-file $laptop
status 2 "setup needs a driver" $inv setup -y
status 2 "--dgpu takes on or off" $inv setup --driver software --dgpu maybe
status 2 "--root takes an absolute path" $inv setup --driver software --root mnt
status 2 "unknown options are refused" $inv drivers --json
status 1 "a missing sample is an error" $inv drivers --proc-file $tmp/none

# 3. the driver sessions get: what the kernel runs, unless something is said
i915=$here/proc/future-i915.txt
safe=$here/proc/safe-graphics.txt
mkdir -p $tmp/auto/etc
sel="$inv select --root $tmp/auto"
status 0 "nothing configured, no GPU driver" $sel --proc-file $laptop
says "^driver=software" "  software rendering"
says "firmware framebuffer" "  with the reason"
status 0 "nothing configured, the kernel runs i915" $sel --proc-file $i915
says "^driver=i915" "  i915 is used"
says "the kernel's i915 driver runs 00:02.0" "  with the reason"
status 0 "two GPUs with drivers" $sel --proc-file $future
says "^driver=i915" "  the one of the display counts"
status 0 "safe graphics boot" $sel --proc-file $safe
says "^driver=software" "  software rendering"
says "gfx=safe" "  with the reason"
echo driver=software > $tmp/auto/etc/invidio.conf
status 0 "driver=software with a running GPU driver" $sel --proc-file $i915
says "^driver=software" "  the setting wins"
echo driver=auto > $tmp/auto/etc/invidio.conf
status 0 "driver=auto" $sel --proc-file $i915
says "^driver=i915" "  is the same as no setting"
echo driver=i915 > $tmp/auto/etc/invidio.conf
status 0 "driver=i915 on a kernel without it" $sel --proc-file $laptop
says "^driver=software" "  falls back to software rendering"
says "^problem=driver 'i915' is not usable" "  and says why"
status 0 "driver=i915 on a safe graphics boot" $sel --proc-file $safe
says "^driver=software" "  software rendering"
if grep -q "^problem=" $tmp/log; then bad "  which is not a problem"; cat $tmp/log; else ok "  which is not a problem"; fi
status 0 "setup --driver auto" $inv setup -y --no-packages --driver auto --root $tmp/auto --proc-file $i915
says "automatic; now i915" "  names what is used now"
if grep -q "^driver=" $tmp/auto/etc/invidio.conf; then bad "  driver= is taken away"; else ok "  driver= is taken away"; fi
status 0 "check with nothing configured" $inv check --root $tmp/auto --proc-file $i915
says "Driver 'i915' is usable" "  names the running driver"

rm -rf $tmp
if [ $failed = 0 ]; then echo "invidio tests: all passed"; else echo "invidio tests: some FAILED"; fi
exit $failed
