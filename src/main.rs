//! invidio — graphics hardware manager for FreeTNU.
//!
//! Finds every GPU (Intel, NVIDIA, AMD, virtual), knows the drivers there are
//! for it and which of them FreeTNU can run today (registry.rs), sets the
//! chosen one up (setup.rs), and controls what the kernel already drives: the
//! laptop panel's backlight and the power state of a discrete GPU that has
//! no driver (the NVIDIA GPU of an Optimus laptop otherwise idles at full
//! power).
//!
//! The kernel side is drivers/gpu.rs in FreeTNU: /proc/driver/gpu,
//! /sys/class/backlight/*, /sys/bus/pci/devices/*/power/control.
#![no_std]
#![no_main]
use tnu::prelude::*;
use tnu::{fs, sys};

mod hw;
mod registry;
mod report;
mod setup;
use hw::{Gpu, Hardware};
use registry::{Driver, State, SOFTWARE};

tnu::entry!(main);

const VERSION: &str = "0.5.1";

fn b(s: &str) -> String { format!("\x1b[1m{}\x1b[0m", s) }
fn green(s: &str) -> String { format!("\x1b[32m{}\x1b[0m", s) }
fn yellow(s: &str) -> String { format!("\x1b[33m{}\x1b[0m", s) }
fn dim(s: &str) -> String { format!("\x1b[2m{}\x1b[0m", s) }
fn fail(e: &str) -> i32 { eprintln!("invidio: {}", e); 1 }

/// What FreeTNU does with a GPU today.
fn role(g: &Gpu) -> String {
    match (g.boot, g.driver.as_str()) {
        (true, "simpledrm") => String::from("display: native resolution through the firmware framebuffer (simpledrm)"),
        (true, "none") => String::from("display: text mode only, the firmware gave no framebuffer"),
        (_, "none") => String::from("no driver: the GPU is idle"),
        (_, d) => format!("kernel driver: {}", d),
    }
}

fn gpu_line(g: &Gpu) -> String {
    format!("{}  {} [{}]  {}, {}", g.addr, b(&g.label()), g.id, g.class_name(), if g.boot { green("drives the display") } else { yellow("secondary") })
}

/// NVIDIA's drivers on Linux, for people who come from there.
fn linux_note(g: &Gpu) -> Option<String> {
    if g.branch.is_empty() { return None; }
    Some(format!("on Linux: NVIDIA driver branch {}; open kernel modules: {}", g.branch, match g.open { "yes" => "supported", "only" => "required", _ => "not supported" }))
}

fn status(reg: &[Driver], hw: &Hardware, simulated: bool) -> i32 {
    println!("{}", b("Graphics hardware"));
    if hw.gpus.is_empty() { println!("  no display controller found"); }
    for g in &hw.gpus {
        println!("  {}", gpu_line(g));
        println!("      {}", role(g));
        if g.is_spare() { println!("      power: {}", match g.power.as_str() { "D3hot" => green("off (D3hot)"), "D3cold" => green("off, without supply (D3cold)"), "D0" if g.driver == "none" => yellow("on (D0): sudo invidio power off --boot saves energy"), "D0" => String::from("on (D0)"), "?" => String::from("cannot be controlled"), p => p.to_string() }); }
        if !simulated { if let Some(w) = setup::failure(g) { println!("      {} {}", yellow("did not start:"), w); } }
        if let Some(n) = linux_note(g) { println!("      {}", dim(&n)); }
    }
    println!("{}", b("Driver"));
    let conf = setup::conf_get("", "driver");
    match conf.as_deref() {
        None | Some("auto") => {
            let now = setup::automatic(reg, hw).map(|s| format!("{}: {}", s.driver.id, s.why)).unwrap_or_default();
            println!("  configured: automatic ({})", now);
        }
        Some(id) => match registry::verify(reg, hw, id) {
            Ok(d) => println!("  configured: {} ({})", d.id, d.title),
            Err(e) => println!("  configured: {} {}: {}", id, yellow("not usable"), e),
        },
    }
    if simulated { return 0; } // the rest is about the running system
    if let Some((id, reason, problem)) = setup::active() {
        println!("  in use: {}{}", id, reason.map(|r| format!(" ({})", r)).unwrap_or_default());
        if let Some(p) = problem { println!("  {}", yellow(&p)); }
    }
    if let Some(v) = setup::conf_get("", "dgpu") { println!("  discrete GPU at boot: {}", v); }
    if let Some(method) = hw.backlight_method() {
        let (cur, max) = brightness_now().unwrap_or((0, 0));
        println!("{}", b("Panel backlight"));
        println!("  {} ({}): {}%", backlight_dir().unwrap_or_default(), method, if max > 0 { cur * 100 / max } else { 0 });
    } else if hw.gpus.iter().any(|g| g.vendor == "intel" && g.boot) {
        println!("{}", b("Panel backlight"));
        println!("  not controllable (if this is a laptop, please send 'invidio report' to the FreeTNU developers)");
    }
    let mesa = fs::read_dir("/usr/lib").map_or(false, |d| d.iter().any(|e| e.name.starts_with("libgallium"))) || fs::exists("/usr/lib/dri/swrast_dri.so") || fs::exists("/usr/lib/xorg/modules/dri/swrast_dri.so");
    let have = |x: bool| if x { green("installed") } else { yellow("not installed (sudo invidio install)") };
    println!("{}", b("User space"));
    println!("  Mesa (OpenGL/EGL, llvmpipe): {}", have(mesa));
    println!("  Vulkan (lavapipe): {}", have(fs::exists("/usr/share/vulkan/icd.d/lvp_icd.x86_64.json")));
    0
}

/// The drivers for every GPU. The table for programs has one line per GPU and
/// driver, the recommended one first; a machine without GPUs has one line
/// with `-` as its address, since software rendering works there too.
fn drivers(reg: &[Driver], hw: &Hardware, tsv: bool) -> i32 {
    let gpus: Vec<Option<&Gpu>> = if hw.gpus.is_empty() { vec![None] } else { hw.gpus.iter().map(Some).collect() };
    for g in gpus {
        if !tsv { println!("{}", match g { Some(g) => gpu_line(g), None => String::from("no display controller found") }); }
        for c in registry::choices(reg, hw, g) {
            let pkgs = c.driver.packages_for(hw).join(" ");
            if tsv {
                let (addr, vendor, name) = match g { Some(g) => (g.addr.as_str(), g.vendor.as_str(), g.name.as_str()), None => ("-", "none", "no display controller") };
                println!("{}", [addr, vendor, name, &c.driver.id, &c.driver.title, c.state.name(), &pkgs, &c.reason].join("\t"));
                continue;
            }
            let st = match c.state { State::Recommended => green("recommended"), State::Available => String::from("available"), State::Unsupported => yellow("unsupported") };
            println!("    {:<12} {}: {}", c.driver.id, c.driver.title, st);
            if !c.reason.is_empty() { println!("                 {}", dim(&c.reason)); }
        }
        if let Some(n) = g.filter(|_| !tsv).and_then(linux_note) { println!("    {}", dim(&n)); }
    }
    0
}

/// The packages of the configured driver, or of the recommended one.
fn install(reg: &[Driver], hw: &Hardware, dry: bool) -> i32 {
    let conf = setup::conf_get("", "driver").and_then(|id| registry::verify(reg, hw, &id).ok());
    let first = hw.gpus.iter().find(|g| g.boot).or(hw.gpus.first());
    let Some(d) = conf.or_else(|| registry::choices(reg, hw, first).into_iter().find(|c| c.state == State::Recommended).map(|c| c.driver)) else { return fail("no usable driver") };
    let pkgs = d.packages_for(hw);
    println!("{} {} ({})", b("driver:"), d.id, d.title);
    println!("{} {}", b("packages:"), pkgs.join(" "));
    if dry { return 0; }
    if sys::geteuid() != 0 { return fail("run as root (sudo invidio install)"); }
    match setup::install_packages("", &pkgs) { Ok(()) => { println!("{}", green("The graphics stack is installed.")); 0 } Err(e) => fail(&e) }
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

fn brightness(arg: Option<&str>) -> Result<(), String> {
    let dir = backlight_dir().ok_or("no controllable backlight (see: invidio report)")?;
    let (cur, max) = brightness_now().filter(|(_, m)| *m > 0).ok_or_else(|| format!("{}: cannot read the brightness", dir))?;
    let Some(a) = arg else { println!("{}%  ({} of {})", cur * 100 / max, cur, max); return Ok(()); };
    // N (raw), N%, +N%, -N%
    let (sign, n) = match a.as_bytes().first() { Some(b'+') => (1, &a[1..]), Some(b'-') => (-1, &a[1..]), _ => (0, a) };
    let (n, percent) = match n.strip_suffix('%') { Some(n) => (n, true), None => (n, false) };
    let n = n.parse::<u32>().map_err(|_| String::from("usage: invidio brightness [N | N% | +N% | -N%]"))? as i64;
    let n = if percent { n * max as i64 / 100 } else { n };
    let target = if sign == 0 { n } else { cur as i64 + sign * n };
    // never fully dark by accident: 1% minimum
    let t = target.clamp((max as i64 / 100).max(1), max as i64);
    fs::write(&format!("{}/brightness", dir), format!("{}\n", t).as_bytes())
        .map_err(|e| format!("cannot set the brightness: {} (run as root, or use the desktop's brightness control)", sys::strerror(e)))?;
    println!("{}%", t as u64 * 100 / max);
    Ok(())
}

// ---------------------------------------------------------------- discrete GPU power

fn power(hw: &Hardware, arg: Option<&str>, boot: bool, deep: bool) -> i32 {
    let spare: Vec<&Gpu> = hw.gpus.iter().filter(|g| g.is_spare()).collect();
    let on = match arg { None => None, Some("on") => Some(true), Some("off") => Some(false), _ => { eprintln!("usage: invidio power [on|off] [--deep] [--boot]"); return 2; } };
    if spare.is_empty() { println!("No discrete GPU besides the one of the display."); return 0; }
    let Some(on) = on else {
        for g in &spare { println!("{} {}: {}", g.addr, g.label(), match g.power.as_str() { "D3hot" => "off", "D3cold" => "off, without supply", "?" => "cannot be controlled", _ => "on" }); }
        return 0;
    };
    let word = if on { "on" } else if deep { "deep" } else { "off" };
    if sys::geteuid() != 0 { return fail(&format!("run as root (sudo invidio power {})", if on { "on" } else { "off" })); }
    let errors = setup::set_power(&spare, on, deep && !on);
    for e in &errors { fail(e); }
    if !errors.is_empty() { return 1; }
    if boot {
        if let Err(e) = setup::conf_set("", &[("dgpu", Some(word))]) { return fail(&e); }
        println!("Applied at every boot ({}).", setup::CONF);
    }
    0
}

// ---------------------------------------------------------------- command line

fn help() {
    println!("invidio {} — graphics hardware manager for FreeTNU", VERSION);
    println!();
    println!("  invidio [status]            GPUs found, the driver in use, what FreeTNU does with them");
    println!("  invidio drivers [--tsv]     the drivers for this hardware and which ones work");
    println!("  invidio setup --driver ID [--dgpu on|off] [--root DIR] [--no-packages] [--dry-run] [-y]");
    println!("                              choose a driver: installs its packages, writes {}", setup::CONF);
    println!("                              (--driver auto: the driver the kernel runs, the default)");
    println!("  invidio check [--root DIR]  is the configured driver usable? (exit status 1: no)");
    println!("  invidio select [--root DIR] the driver graphical sessions get at the next boot, and why");
    println!("  invidio install [--dry-run] install the packages of the driver");
    println!("  invidio brightness [N%|+N%|-N%]   panel backlight");
    println!("  invidio power [on|off] [--deep] [--boot]   power the discrete GPU (NVIDIA Optimus) up or down");
    println!("                              (--deep: take its supply away too, where the laptop can)");
    println!("  invidio report              details for a bug report");
    println!("  invidio report --file [PATH]  everything about graphics on this machine in one file:");
    println!("                              PATH, or /var/log/invidio-report-DATE.txt and, started");
    println!("                              from a FreeTNU USB stick, FREETNU-REPORT.TXT on the stick");
    println!();
    println!("  --proc-file FILE  read FILE in place of {} (for tests: status, drivers,", hw::PROC);
    println!("                    check, report, install --dry-run, setup with --dry-run or --root)");
}

fn usage(e: &str) -> i32 { eprintln!("invidio: {} (see: invidio help)", e); 2 }

/// --root: an absolute path to another system. "/" is the running one.
fn root_dir(v: &str) -> Result<String, &'static str> {
    if !v.starts_with('/') || v.split('/').any(|c| c == "..") { return Err("--root needs an absolute path"); }
    let r = v.trim_end_matches('/').to_string();
    // another name of the running system: its settings would be written, not applied
    if !r.is_empty() { if let (Ok(a), Ok(b)) = (sys::stat(&r), sys::stat("/")) { if (a.dev, a.ino) == (b.dev, b.ino) { return Ok(String::new()); } } }
    Ok(r)
}

fn main() -> i32 {
    let a: Vec<String> = tnu::env::args().into_iter().skip(1).collect();
    let mut pos: Vec<&str> = Vec::new();
    let (mut driver, mut dgpu, mut root, mut file) = (None, None, None, None);
    let (mut tsv, mut boot_too, mut deep, mut dry, mut yes, mut packages, mut to_file) = (false, false, false, false, false, true, false);
    let mut used: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < a.len() {
        let (name, inline) = match a[i].split_once('=') { Some((n, v)) if n.starts_with("--") => (n, Some(v)), _ => (a[i].as_str(), None) };
        let takes = matches!(name, "--driver" | "--dgpu" | "--root" | "--proc-file");
        let val = if takes { match inline.or_else(|| { i += 1; a.get(i).map(|s| s.as_str()) }) { Some(v) if !v.is_empty() => v, _ => return usage(&format!("{} needs a value", name)) } } else { "" };
        if inline.is_some() && !takes { return usage(&format!("unknown option {}", name)); }
        match name {
            "--driver" => driver = Some(val.to_string()),
            "--dgpu" => dgpu = Some(match val { "on" => true, "off" => false, _ => return usage("--dgpu is on or off") }),
            "--root" => root = Some(match root_dir(val) { Ok(r) => r, Err(e) => return usage(e) }),
            "--proc-file" => file = Some(val),
            "--tsv" => tsv = true, "--file" => to_file = true, "--boot" => boot_too = true, "--deep" => deep = true, "--dry-run" => dry = true, "-y" | "--yes" => yes = true, "--no-packages" => packages = false,
            "--help" | "-h" => { help(); return 0; }
            "--version" => { println!("invidio {}", VERSION); return 0; }
            // `invidio brightness -5%` is a value
            n if n.starts_with("--") || (n.starts_with('-') && !n[1..].starts_with(|c: char| c.is_ascii_digit())) => return usage(&format!("unknown option {}", n)),
            _ => { pos.push(&a[i]); i += 1; continue; }
        }
        used.push(name);
        i += 1;
    }
    let cmd = pos.first().copied().unwrap_or("status");
    // options that do not belong to the command are mistakes, not noise
    let allowed: &[&str] = match cmd {
        "status" | "list" | "detect" => &["--proc-file"],
        "drivers" => &["--proc-file", "--tsv"],
        "check" | "select" => &["--proc-file", "--root"],
        "report" => &["--proc-file", "--file"],
        "install" => &["--proc-file", "--dry-run", "-y", "--yes"],
        "setup" => &["--proc-file", "--driver", "--dgpu", "--root", "--no-packages", "--dry-run", "-y", "--yes"],
        "power" => &["--boot", "--deep"],
        _ => &[],
    };
    if let Some(o) = used.iter().find(|o| !allowed.contains(o)) { return usage(&format!("{} does not go with '{}'", o, cmd)); }
    if pos.len() > if matches!(cmd, "power" | "brightness" | "bl") || cmd == "report" && to_file { 2 } else { 1 } { return usage(&format!("unexpected argument '{}'", pos[pos.len() - 1])); }
    match cmd {
        "help" => { help(); return 0; }
        "version" => { println!("invidio {}", VERSION); return 0; }
        "report" if !to_file => { print!("{}", report::short(file)); return 0; }
        "brightness" | "bl" => return match brightness(pos.get(1).copied()) { Ok(()) => 0, Err(e) => fail(&e) },
        "status" | "list" | "detect" | "drivers" | "check" | "select" | "install" | "setup" | "power" | "boot" | "report" => {}
        c => return usage(&format!("unknown command '{}'", c)),
    }
    // a simulated machine must not change the real one
    let root = root.unwrap_or_default();
    if file.is_some() && (cmd == "install" && !dry || cmd == "setup" && !dry && root.is_empty()) { return usage("--proc-file only goes with --dry-run (setup: or --root)"); }
    let (reg, errors) = registry::load();
    for e in &errors { eprintln!("invidio: {}", e); }
    let hw = hw::detect(file);
    if cmd == "boot" { return setup::boot(&reg, &hw, |v| brightness(Some(v))); }
    if cmd == "report" { return report::write(&reg, &hw, pos.get(1).copied()); }
    let hw = match hw { Ok(h) => h, Err(e) => return fail(&e) };
    match cmd {
        "drivers" => drivers(&reg, &hw, tsv),
        "check" => setup::check(&reg, &hw, &root),
        // what `boot` would decide, for scripts and tests
        "select" => match setup::select(&reg, &hw, &root, if file.is_some() { None } else { setup::render_option() }.as_deref()) {
            Some(s) => {
                println!("driver={}\nreason={}", s.driver.id, s.why);
                if let Some(p) = s.problem { println!("problem={}", p); }
                0
            }
            None => fail("the driver registry has no software renderer"),
        },
        "install" => install(&reg, &hw, dry),
        "power" => power(&hw, pos.get(1).copied(), boot_too, deep),
        "setup" => {
            let Some(driver) = driver else { return usage(&format!("setup needs --driver ID, for example --driver {}", SOFTWARE)) };
            match setup::setup(&reg, &hw, &setup::Options { driver, dgpu, root, packages, yes, dry }) { Ok(()) => 0, Err(e) => fail(&e) }
        }
        _ => status(&reg, &hw, file.is_some()),
    }
}
