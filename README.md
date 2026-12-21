# invidio

**Graphics hardware manager for [FreeTNU](https://github.com/tnuproject/freetnu)** —
it finds every GPU in the machine, says plainly what FreeTNU can do with each
one, installs the graphics stack that matches, and controls what the kernel
already drives: the laptop panel's backlight and the power of a discrete GPU.

```
$ invidio
Graphics hardware
  00:02.0  INTEL Tiger Lake (Xe, Gen12) [8086:9a49]  drives the display
      display: native resolution through the firmware framebuffer (simpledrm); 3D: Mesa llvmpipe (CPU)
  01:00.0  NVIDIA Ampere [10de:25a2]  secondary
      no driver: the GPU is idle (it can be powered down)
      power: off (D3hot)
Panel backlight
  /sys/class/backlight/intel_backlight (edp-aux-dpcd): 80%
```

## Commands

| | |
|---|---|
| `invidio` | GPUs found, their role and what FreeTNU does with them |
| `sudo invidio install` | install Mesa (OpenGL/EGL/GLES), Vulkan (lavapipe) and tools for this hardware |
| `invidio brightness [N%\|+N%\|-N%]` | panel backlight |
| `sudo invidio power off [--boot]` | power the discrete GPU down (NVIDIA Optimus); `--boot` keeps it off at every boot |
| `invidio report` | everything the kernel found, for a bug report |

## What works today

| Hardware | Display | 3D | Extras |
|---|---|---|---|
| Intel Gen9 – Xe (Skylake … Raptor Lake) | firmware framebuffer, native resolution (simpledrm) | Mesa llvmpipe / lavapipe on the CPU | backlight: PCH PWM (LCD) or eDP AUX DPCD (OLED) |
| NVIDIA (Maxwell … Blackwell), Optimus | — (the panel is wired to the iGPU) | — | power down to D3hot |
| NVIDIA / AMD as the only GPU | firmware framebuffer | CPU | — |
| QEMU, VirtualBox, VMware | firmware framebuffer | CPU | — |

The kernel side is `kernel/src/drivers/gpu.rs` in FreeTNU: it identifies the
GPUs, publishes `/proc/driver/gpu`, `/sys/class/backlight/intel_backlight`
and `/sys/bus/pci/devices/*/power/control`. Plasma and `brightnessctl` set the
brightness through logind's `SetBrightness` (tnu-logind), with no root needed.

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

## Building

invidio is built as part of FreeTNU's user space (it uses FreeTNU's `tnu`
runtime): FreeTNU includes this repository as the `invidio/` submodule and
installs `/usr/bin/invidio`.

## License

BSD 2-Clause, like FreeTNU.
