# invidio

**Graphics hardware manager for [FreeTNU](https://github.com/tnuproject/freetnu)** —
it finds every GPU in the machine, says plainly which drivers exist for it and
which of them FreeTNU can run, sets the chosen one up, and controls what the
kernel already drives: the laptop panel's backlight and the power of a
discrete GPU.

```
$ invidio
Graphics hardware
  00:02.0  INTEL Tiger Lake (Xe, Gen12) [8086:9a49]  integrated, drives the display
      display: native resolution through the firmware framebuffer (simpledrm)
  01:00.0  NVIDIA Ampere GA107 (GeForce RTX 3050) [10de:25a2]  discrete, secondary
      no driver: the GPU is idle
      power: off (D3hot)
      on Linux: NVIDIA driver branch 580 or later; open kernel modules: supported
Driver
  configured: automatic (software: no GPU driver runs 00:02.0 [8086:9a49]: the display is the firmware framebuffer)
  in use: software (no GPU driver runs 00:02.0 [8086:9a49]: the display is the firmware framebuffer)
  discrete GPU at boot: off
Panel backlight
  /sys/class/backlight/intel_backlight (edp-aux-dpcd): 80%
```

## Commands

| | |
|---|---|
| `invidio` | GPUs found, their role, the configured driver and the one in use |
| `invidio drivers [--tsv]` | the drivers for this hardware: recommended, available, or unsupported and why |
| `sudo invidio setup --driver ID` | choose a driver: checks it, installs its packages, writes `/etc/invidio.conf` |
| `sudo invidio setup --driver auto` | back to the default: the driver the kernel runs the display with |
| `invidio check` | is the configured driver usable? Exit status 1 and the reason if not |
| `invidio select` | the driver graphical sessions get at the next boot, and why (`driver=`, `reason=`, `problem=`) |
| `sudo invidio install` | install the packages of the configured (or recommended) driver |
| `invidio brightness [N%\|+N%\|-N%]` | panel backlight |
| `sudo invidio power off [--boot]` | power the discrete GPU down (NVIDIA Optimus); `--boot` keeps it off at every boot |
| `invidio report` | everything the kernel found, for a bug report |
| `sudo invidio report --file [PATH]` | the whole picture in one text file, see below |

`setup` also takes `--dgpu on|off` (power of the discrete GPU at boot),
`--root DIR` (configure the system in DIR and leave the running one alone; for
installers), `--no-packages`, `--dry-run` and `-y`. Everything is checked before
anything changes, and the settings are written last.

The table of `--tsv` has one line per GPU and driver, the recommended one first:
PCI address, vendor, GPU, driver id, title, state, packages, reason. A machine
without a display controller has one line with `-` as its address.

Exit status: 0 success, 1 failure, 2 wrong usage.

## Settings

`/etc/invidio.conf`, applied at every boot (`invidio boot`, run by bootd):

    driver=software     a driver id of `invidio drivers`, or `auto` (the default)
    dgpu=off            power of a discrete GPU that does not drive the display
    brightness=60%      panel backlight

Which driver's settings graphical sessions get is decided at every boot, in
this order:

1. the kernel was started with `gfx=safe` (the "safe graphics" entry of the
   boot menu) or with `gfx.render=software`: software rendering;
2. `driver=ID` is configured: that driver. If it is not usable any more
   (another kernel, another graphics card), the boot falls back to software
   rendering, logs the reason to dmesg and `/var/log/bootd/`, and `invidio`
   shows it;
3. nothing is configured, or `driver=auto`: the driver the kernel runs the
   display's GPU with (`driver=` of its line in `/proc/driver/gpu`), if the
   registry knows it; software rendering while that is the firmware
   framebuffer.

So a system needs no configuration to use a GPU driver once the kernel has
one for its hardware, and `driver=software` keeps it off. The settings are
written to `/run/invidio/env.sh` and the decision, with its reason, to
`/run/invidio/active`.

## Reports

`invidio report --file` writes one text file with everything about graphics on
the machine: system and kernel command line, `/proc/driver/gpu`, the PCI
devices, the driver chosen and why, the DRM devices with their outputs, modes
and EDID, driver images and firmware files, the versions of the graphics
packages, the logs of the display manager and of the session, and the kernel's
messages. It holds no file contents of yours, but serial numbers, network
addresses and user names can appear in the kernel's messages: read it before
sending it.

With a path, that file is written. Without one, the report goes to
`/var/log/invidio-report-DATE.txt` and, if a FreeTNU USB stick is plugged in
(the one the system was started from, for example), also to its FAT partition
as `FREETNU-REPORT.TXT`, where any other computer can read it. Only such a
stick is written to: a disk that carries FreeTNU's ISO image.

## What works today

| Hardware | Display | 3D | Extras |
|---|---|---|---|
| Intel Gen9 – Xe (Skylake … Raptor Lake, Arc A) | firmware framebuffer, native resolution (simpledrm) | Mesa llvmpipe / lavapipe on the CPU | backlight: PCH PWM (LCD) or eDP AUX DPCD (OLED) |
| Intel Meteor Lake and later | firmware framebuffer | CPU | backlight only where the PCH PWM is in use |
| Intel before Gen9 | firmware framebuffer | CPU | — |
| NVIDIA or AMD, not driving the display (Optimus) | — | — | power down to D3hot |
| NVIDIA or AMD driving the display | firmware framebuffer | CPU | — |
| QEMU, VirtualBox, VMware | firmware framebuffer | CPU | — |

So `software` is the only driver that can be set up today. The others are listed
with the reason: `i915`, `xe`, `amdgpu` and `nouveau` are parts of the Linux
kernel that have not been ported; `nvidia` is a binary module for the Linux
kernel, and `nvidia-open` is built for it too.

The kernel side is `kernel/src/drivers/gpu.rs` in FreeTNU: it identifies the
GPUs, publishes `/proc/driver/gpu`, `/sys/class/backlight/intel_backlight`
and `/sys/bus/pci/devices/*/power/control`. Plasma and `brightnessctl` set the
brightness through logind's `SetBrightness` (tnu-logind), with no root needed.

### NVIDIA generations

`data/gpus.tbl` names the chips from their PCI ids. As information, `invidio`
also says which branch of NVIDIA's driver supports them on Linux:

| Generation | Branch on Linux | Open kernel modules |
|---|---|---|
| Fermi | 390 (legacy) | no |
| Kepler | 470 (legacy) | no |
| Maxwell, Pascal, Volta | 580 (the last one) | no |
| Turing, Ampere, Hopper, Ada Lovelace | 580 or later | yes |
| Blackwell (RTX 50) | 580 or later | required |

## Adding a driver

Drivers are data. The files of `data/drivers.d` are built in; files in
`/usr/share/invidio/drivers.d` (packages) and `/etc/invidio/drivers.d` (the
administrator) add drivers, or replace the one with the same id:

    id=nouveau
    title=nouveau (open source, Linux kernel)
    match=10de:*                    VENDOR:*, VENDOR:ID, VENDOR:FIRST-LAST or *; repeatable
    kernel=nouveau                  the kernel driver it needs (none: always usable)
    priority=50                     the usable driver with the highest one is recommended
    packages=mesa-dri-gallium ...   repeatable
    env=NAME=VALUE                  for graphical sessions; repeatable
    unsupported=...                 shown while the kernel does not have the driver;
                                    {branch} is NVIDIA's driver branch for the GPU

A driver is usable when the kernel names it on the `drivers:` line of
`/proc/driver/gpu` (or reports it as the `driver=` of a GPU). A new kernel
driver only has to do that: `invidio`, both installers and the boot then offer
and use it. A file with a mistake is reported and ignored.

## Why not NVIDIA's driver

NVIDIA's driver is a binary Linux kernel module plus a glibc user space.
FreeTNU has its own kernel (with the Linux system call ABI) and a musl user
space, so neither part can load. Hardware acceleration needs real kernel
drivers:

1. **Intel display engine** — mode setting, page flips and multiple outputs
   without the firmware framebuffer (the i915 *display* part).
2. **Intel GT** — command submission (GuC/execlists) and memory management, so
   Mesa's `iris` and `anv` drivers can run.
3. **nouveau** for NVIDIA — a port of the open-source driver through a
   compatibility layer, starting with the display and power management.

Each is a large project; invidio is where they will land.

## Building and testing

invidio is built as part of FreeTNU's user space (it uses FreeTNU's `tnu`
runtime): FreeTNU includes this repository as the `invidio/` submodule and
installs `/usr/bin/invidio`.

`--proc-file FILE` reads a copy of `/proc/driver/gpu` in place of the real one,
to see what invidio does on hardware you do not have. It works with the commands
that only read, with `--dry-run`, and with `setup --root`. `tests/proc` has
samples: a Tiger Lake laptop with an RTX 3050, an NVIDIA-only and an AMD
desktop, QEMU, no GPU, all NVIDIA generations since Kepler, and a future kernel
with nouveau. On FreeTNU, as root:

    sh tests/run.sh

compares the tables with `tests/expected` and tests `setup` and `check` in a
scratch directory. FreeTNU's `tests/qemu/invidio.sh` runs it in QEMU, together
with the packages, `--root` and the fallback at boot.

## License

BSD 2-Clause, like FreeTNU.
