//! invidio — graphics hardware manager for FreeTNU.
//!
//! Finds every GPU (Intel, NVIDIA, AMD, virtual), tells what FreeTNU does
//! with each one today, installs the user-space graphics stack that matches
//! (Mesa, Vulkan), and controls what the kernel can already drive: the
//! laptop panel's backlight and the power state of a discrete GPU that has
//! no driver (the NVIDIA GPU of an Optimus laptop otherwise idles at full
//! power).
//!
//! The kernel side is drivers/gpu.rs in FreeTNU: /proc/driver/gpu,
//! /sys/class/backlight/*, /sys/bus/pci/devices/*/power/control.
#![no_std]
#![no_main]
use tnu::prelude::*;
use tnu::{fs, process, sys};

tnu::entry!(main);

const CONF: &str = "/etc/invidio.conf";
const VERSION: &str = "0.1.0";

struct Gpu { addr: String, vendor: String, id: String, family: String, gen: u32, boot: bool, power: String, driver: String }

fn gpus() -> (Vec<Gpu>, Vec<(String, String)>, Vec<String>) {
    let t = fs::read_to_string("/proc/driver/gpu").unwrap_or_default();
    let mut v = Vec::new();
    let mut bl = Vec::new();
    let mut notes = Vec::new();
    for l in t.lines() {
        if let Some(r) = l.strip_prefix("gpu: ") {
            let mut g = Gpu { addr: String::new(), vendor: String::new(), id: String::new(), family: String::new(), gen: 0, boot: false, power: String::new(), driver: String::new() };
            g.addr = r.split_whitespace().next().unwrap_or("").to_string();
            let mut rest = r;
            while let Some(p) = rest.find('=') {
                let key = rest[..p].rsplit(' ').next().unwrap_or("").to_string();
                let after = &rest[p + 1..];
                let (val, next) = if let Some(q) = after.strip_prefix('"') {
                    let e = q.find('"').unwrap_or(q.len());
                    (q[..e].to_string(), &q[(e + 1).min(q.len())..])
                } else {
                    let e = after.find(' ').unwrap_or(after.len());
                    (after[..e].to_string(), &after[e..])
                };
                match key.as_str() {
                    "vendor" => g.vendor = val, "id" => g.id = val, "family" => g.family = val, "gen" => g.gen = val.parse().unwrap_or(0),
                    "boot_display" => g.boot = val == "1", "power" => g.power = val, "driver" => g.driver = val, _ => {}
                }
                rest = next;
            }
            v.push(g);
        } else if let Some(r) = l.strip_prefix("backlight: ") {
            for kv in r.split_whitespace() { if let Some((k, x)) = kv.split_once('=') { bl.push((k.to_string(), x.to_string())); } }
        } else if !l.trim().is_empty() {
            notes.push(l.to_string());
        }
    }
    (v, bl, notes)
}

fn b(s: &str) -> String { format!("\x1b[1m{}\x1b[0m", s) }
fn green(s: &str) -> String { format!("\x1b[32m{}\x1b[0m", s) }
fn yellow(s: &str) -> String { format!("\x1b[33m{}\x1b[0m", s) }

/// What FreeTNU does with a GPU today, and what it would take to do more.
fn support(g: &Gpu) -> (String, String) {
    match g.vendor.as_str() {
        "intel" => (
            if g.boot { String::from("display: native resolution through the firmware framebuffer (simpledrm); 3D: Mesa llvmpipe (CPU)") }
            else { String::from("not driving a display") },
            String::from("hardware 3D/video needs an i915/xe kernel driver (planned in invidio: display engine first, then the GT)"),
        ),
        "nvidia" => (
            String::from(if g.boot { "display: firmware framebuffer (simpledrm); 3D: Mesa llvmpipe (CPU)" } else { "no driver: the GPU is idle (it can be powered down)" }),
            String::from("NVIDIA's driver is a Linux kernel module with glibc user space and cannot run on FreeTNU; nouveau (open source) is the planned path"),
        ),
        "amd" => (
            String::from(if g.boot { "display: firmware framebuffer (simpledrm); 3D: Mesa llvmpipe (CPU)" } else { "no driver" }),
            String::from("hardware 3D needs the amdgpu kernel driver (not ported)"),
        ),
        _ => (String::from("display: firmware framebuffer (simpledrm); 3D: Mesa llvmpipe (CPU)"), String::new()),
    }
}

fn status() -> i32 {
    let (list, bl, _) = gpus();
    if list.is_empty() {
        println!("invidio: no display controller found (or this kernel has no /proc/driver/gpu: update FreeTNU)");
        return 1;
    }
    println!("{}", b("Graphics hardware"));
    for g in &list {
        let role = if g.boot { green("drives the display") } else { yellow("secondary") };
        println!("  {}  {} {} [{}]  {}", g.addr, b(&g.vendor.to_ascii_uppercase()), g.family, g.id, role);
        let (now, next) = support(g);
        println!("      {}", now);
        if !g.boot { println!("      power: {}", match g.power.as_str() { "D3hot" => green("off (D3hot)"), "D0" => yellow("on (D0, idle at full power)"), p => p.to_string() }); }
        if !next.is_empty() { println!("      \x1b[2m{}\x1b[0m", next); }
    }
    let method = bl.iter().find(|(k, _)| k == "method").map(|(_, v)| v.clone()).unwrap_or_default();
    if !method.is_empty() && method != "none" {
        let (cur, max) = brightness_now().unwrap_or((0, 0));
        println!("{}", b("Panel backlight"));
        println!("  {} ({}): {}%", backlight_dir().unwrap_or_default(), method, if max > 0 { cur * 100 / max } else { 0 });
    } else if list.iter().any(|g| g.vendor == "intel" && g.boot) {
        println!("{}", b("Panel backlight"));
        println!("  not controllable yet on this panel (send 'invidio report' to the FreeTNU developers)");
    }
    let mesa = fs::exists("/usr/lib/dri/swrast_dri.so") || fs::exists("/usr/lib/xorg/modules/dri/swrast_dri.so") || fs::exists("/usr/lib/libgallium-24.2.8.so") || fs::read_dir("/usr/lib").map_or(false, |d| d.iter().any(|e| e.name.starts_with("libgallium")));
    println!("{}", b("User space"));
    println!("  Mesa (OpenGL/EGL, llvmpipe): {}", if mesa { green("installed") } else { yellow("not installed (invidio install)") });
    println!("  Vulkan (lavapipe): {}", if fs::exists("/usr/share/vulkan/icd.d/lvp_icd.x86_64.json") { green("installed") } else { yellow("not installed (invidio install)") });
    0
}

fn report() -> i32 {
    print!("{}", fs::read_to_string("/proc/driver/gpu").unwrap_or_else(|_| String::from("no /proc/driver/gpu\n")));
    for l in fs::read_to_string("/proc/pci").unwrap_or_default().lines() {
        if l.contains(" 03") || l.to_ascii_lowercase().contains("vga") || l.contains("10de:") { println!("pci: {}", l); }
    }
    let u = sys::uname();
    println!("kernel: {} {}", u.sysname, u.release);
    0
}

/// Packages for the GPUs found: what works on FreeTNU today.
fn packages(list: &[Gpu]) -> Vec<&'static str> {
    let mut p = vec!["mesa-dri-gallium", "mesa-egl", "mesa-gbm", "mesa-gl", "mesa-gles", "mesa-utils", "vulkan-loader", "mesa-vulkan-swrast", "vulkan-tools"];
    if list.iter().any(|g| g.vendor == "intel" && !g.family.contains("unknown")) { p.push("brightnessctl"); }
    p
}

fn install(dry: bool) -> i32 {
    let (list, _, _) = gpus();
    if list.is_empty() { eprintln!("invidio: no GPU found"); return 1; }
    for g in &list {
        println!("{} {} {}", b("found:"), g.vendor.to_ascii_uppercase(), g.family);
        if g.vendor == "nvidia" {
            println!("  The NVIDIA driver cannot be installed: it is a Linux kernel module (and a glibc user space).");
            println!("  FreeTNU renders with Mesa on the CPU; the GPU can be powered down: invidio power off");
        }
    }
    let pkgs = packages(&list);
    println!("{} {}", b("packages:"), pkgs.join(" "));
    if dry { return 0; }
    if sys::geteuid() != 0 { eprintln!("invidio: run as root (sudo invidio install)"); return 1; }
    let mut argv = vec!["tpkg", "install", "-y"];
    argv.extend(pkgs.iter());
    if process::run(&["tpkg", "update"]) != 0 { return 1; }
    let r = process::run(&argv);
    if r == 0 { let _ = process::run(&["tpkg", "triggers"]); println!("{}", green("Graphics stack installed.")); }
    r
}

// ---------------------------------------------------------------- backlight

fn backlight_dir() -> Option<String> {
    let d = fs::read_dir("/sys/class/backlight").ok()?;
    d.iter().map(|e| format!("/sys/class/backlight/{}", e.name)).next()
}

fn brightness_now() -> Option<(u64, u64)> {
    let d = backlight_dir()?;
    let cur = fs::read_to_string(&format!("{}/brightness", d)).ok()?.trim().parse().ok()?;
    let max = fs::read_to_string(&format!("{}/max_brightness", d)).ok()?.trim().parse().ok()?;
    Some((cur, max))
}

fn brightness(arg: Option<&str>) -> i32 {
    let Some(dir) = backlight_dir() else { eprintln!("invidio: no controllable backlight (see: invidio report)"); return 1; };
    let Some((cur, max)) = brightness_now() else { return 1 };
    let Some(a) = arg else { println!("{}%  ({} of {})", if max > 0 { cur * 100 / max } else { 0 }, cur, max); return 0; };
    // N (raw), N%, +N%, -N%
    let pct = |s: &str| -> Option<i64> { s.strip_suffix('%')?.parse::<i64>().ok() };
    let target: i64 = if let Some(r) = a.strip_prefix('+') { cur as i64 + pct(r).map_or(r.parse().unwrap_or(0), |p| p * max as i64 / 100) }
        else if let Some(r) = a.strip_prefix('-') { cur as i64 - pct(r).map_or(r.parse().unwrap_or(0), |p| p * max as i64 / 100) }
        else if let Some(p) = pct(a) { p * max as i64 / 100 }
        else { match a.parse() { Ok(v) => v, Err(_) => { eprintln!("usage: invidio brightness [N | N% | +N% | -N%]"); return 2; } } };
    // never fully dark by accident: 1% minimum
    let t = target.clamp((max as i64 / 100).max(1), max as i64);
    if fs::write(&format!("{}/brightness", dir), format!("{}\n", t).as_bytes()).is_err() {
        eprintln!("invidio: cannot set the brightness (run as root, or from the desktop's brightness control)");
        return 1;
    }
    println!("{}%", t as u64 * 100 / max.max(1));
    0
}

// ---------------------------------------------------------------- discrete GPU power

fn power(arg: Option<&str>, boot: bool) -> i32 {
    let (list, _, _) = gpus();
    let sec: Vec<&Gpu> = list.iter().filter(|g| !g.boot).collect();
    if sec.is_empty() { println!("No secondary GPU: the only GPU drives the display."); return 0; }
    let Some(a) = arg else {
        for g in &sec { println!("{} {} {}: {}", g.addr, g.vendor.to_ascii_uppercase(), g.family, if g.power == "D3hot" { "off" } else { "on" }); }
        return 0;
    };
    let want = match a { "off" => "auto", "on" => "on", _ => { eprintln!("usage: invidio power [on|off] [--boot]"); return 2; } };
    if sys::geteuid() != 0 { eprintln!("invidio: run as root (sudo invidio power {})", a); return 1; }
    let mut rc = 0;
    for g in &sec {
        let p = format!("/sys/bus/pci/devices/0000:{}/power/control", g.addr);
        if fs::write(&p, want.as_bytes()).is_err() { eprintln!("invidio: {}: cannot change the power state", g.addr); rc = 1; }
        else { println!("{} {} {}: {}", g.addr, g.vendor.to_ascii_uppercase(), g.family, if want == "auto" { "powered off" } else { "powered on" }); }
    }
    if boot {
        let mut c: Vec<String> = fs::read_to_string(CONF).unwrap_or_default().lines().filter(|l| !l.starts_with("dgpu=")).map(String::from).collect();
        c.push(format!("dgpu={}", a));
        let _ = fs::write(CONF, (c.join("\n") + "\n").as_bytes());
        println!("Applied at every boot ({}).", CONF);
    }
    rc
}

/// At boot (bootd): apply /etc/invidio.conf
fn boot() -> i32 {
    let c = fs::read_to_string(CONF).unwrap_or_default();
    for l in c.lines() {
        if let Some(v) = l.strip_prefix("dgpu=") { let _ = power(Some(v.trim()), false); }
        if let Some(v) = l.strip_prefix("brightness=") { let _ = brightness(Some(v.trim())); }
    }
    0
}

fn help() {
    println!("invidio {} — graphics hardware manager for FreeTNU", VERSION);
    println!();
    println!("  invidio [status]            GPUs found and what FreeTNU does with them");
    println!("  invidio install [--dry-run] install the graphics stack for this hardware");
    println!("  invidio brightness [N%|+N%|-N%]   panel backlight");
    println!("  invidio power [on|off] [--boot]   power the discrete GPU (NVIDIA Optimus) up or down");
    println!("  invidio report              details for a bug report");
}

fn main() -> i32 {
    let a: Vec<String> = tnu::env::args().into_iter().skip(1).collect();
    let flag = |f: &str| a.iter().any(|x| x == f);
    let pos: Vec<&str> = a.iter().filter(|x| !x.starts_with("--")).map(|s| s.as_str()).collect();
    match pos.first().copied().unwrap_or("status") {
        "status" | "list" | "detect" => status(),
        "install" => install(flag("--dry-run")),
        "brightness" | "bl" => brightness(pos.get(1).copied()),
        "power" => power(pos.get(1).copied(), flag("--boot")),
        "report" => report(),
        "boot" => boot(),
        "version" | "--version" => { println!("invidio {}", VERSION); 0 }
        _ => { help(); if flag("--help") || pos.first() == Some(&"help") { 0 } else { 2 } }
    }
}
