//! Choosing a driver: /etc/invidio.conf, the packages, and what is applied
//! at boot.
use crate::hw::{Gpu, Hardware};
use crate::registry::{self, Driver, SOFTWARE};
use tnu::prelude::*;
use tnu::{fs, process, sys};

pub const CONF: &str = "/etc/invidio.conf";
/// What this boot uses: `active` (key=value, for `invidio status`) and
/// `env.sh`, read by the graphical session (/etc/xdg/plasma-workspace/env).
const RUN: &str = "/run/invidio";

// ---------------------------------------------------------------- files

/// Replace a file in one step: a crash leaves the old or the new content,
/// never half of it. A symlink at `path` is replaced, not followed.
fn write_atomic(path: &str, data: &str) -> Result<(), String> {
    let tmp = format!("{}.new-{}", path, sys::getpid());
    let fail = |e: i64| { sys::unlink(&tmp); Err(format!("{}: {}", path, sys::strerror(e))) };
    sys::unlink(&tmp);
    let fd = sys::open(&tmp, sys::O_WRONLY | sys::O_CREAT | sys::O_EXCL, 0o644);
    if fd < 0 { return Err(format!("{}: {}", path, sys::strerror(fd))); }
    let f = fs::File { fd: fd as i32 };
    if !f.write(data.as_bytes()) { return fail(-28); }
    let r = sys::fsync(f.fd);
    if r < 0 { return fail(r); }
    drop(f);
    sys::chmod(&tmp, 0o644); // whatever the umask of the caller
    let r = sys::rename(&tmp, path);
    if r < 0 { return fail(r); }
    // the new name itself reaches the disk
    let d = sys::open(&fs::dirname(path), sys::O_RDONLY | sys::O_DIRECTORY, 0);
    if d >= 0 { sys::fsync(d as i32); sys::close(d as i32); }
    Ok(())
}

/// A value of invidio.conf (the last line with the key counts).
pub fn conf_get(root: &str, key: &str) -> Option<String> {
    fs::read_to_string(&format!("{}{}", root, CONF)).ok()?.lines().rev()
        .find_map(|l| l.trim().split_once('=').filter(|(k, _)| k.trim() == key).map(|(_, v)| v.trim().to_string()))
        .filter(|v| !v.is_empty())
}

/// Change some keys (None removes one); other lines and comments stay.
pub fn conf_set(root: &str, set: &[(&str, Option<&str>)]) -> Result<(), String> {
    let path = format!("{}{}", root, CONF);
    let old = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(-2) => String::from("# invidio: driver=ID, dgpu=on|off|deep, brightness=N% (applied at boot)\n"),
        Err(e) => return Err(format!("{}: {}", path, sys::strerror(e))),
    };
    let mut out: Vec<String> = old.lines().filter(|l| !l.trim().split_once('=').map_or(false, |(k, _)| set.iter().any(|(s, _)| *s == k.trim()))).map(String::from).collect();
    for (k, v) in set { if let Some(v) = v { out.push(format!("{}={}", k, v)); } }
    write_atomic(&path, &(out.join("\n") + "\n"))
}

// ---------------------------------------------------------------- packages

fn missing(root: &str, pkgs: &[String]) -> Vec<String> {
    pkgs.iter().filter(|p| !fs::exists(&format!("{}/var/tpkg/installed/{}/manifest", root, p))).cloned().collect()
}

/// Run tpkg, on the system in `root` if there is one: chrooted, so that it
/// uses that system's package database and repositories.
fn tpkg(root: &str, args: &[&str]) -> i32 {
    let mut argv = vec!["tpkg"];
    argv.extend(args);
    if root.is_empty() { return process::run(&argv); }
    tnu::io::flush();
    let pid = sys::fork();
    if pid < 0 { return 126; }
    if pid == 0 {
        let r = sys::chroot(root);
        if r < 0 { eprintln!("invidio: chroot {}: {}", root, sys::strerror(r)); sys::exit(126); }
        sys::chdir("/");
        let env = [String::from("PATH=/bin:/sbin:/usr/bin:/usr/sbin"), String::from("HOME=/root"), String::from("LANG=C.UTF-8")];
        let r = sys::execve("/usr/bin/tpkg", &argv, &env);
        eprintln!("invidio: {}/usr/bin/tpkg: {}", root, sys::strerror(r));
        sys::exit(127);
    }
    process::wait(pid as i32)
}

/// Install what is missing of `pkgs`. Nothing missing: no network needed.
pub fn install_packages(root: &str, pkgs: &[String]) -> Result<(), String> {
    let need = missing(root, pkgs);
    if need.is_empty() { return Ok(()); }
    // tpkg and curl need /dev and /proc in there; mounts already made stay
    let mut mounted: Vec<String> = Vec::new();
    if !root.is_empty() {
        let mounts = fs::read_to_string("/proc/mounts").unwrap_or_default();
        for (src, fstype, flags) in [("/dev", "", sys::MS_BIND | sys::MS_REC), ("proc", "proc", 0)] {
            let t = format!("{}/{}", root, src.trim_start_matches('/'));
            if mounts.lines().any(|l| l.split_whitespace().nth(1) == Some(t.as_str())) { continue; }
            let _ = fs::mkdir_p(&t, 0o755);
            let r = sys::mount(src, &t, fstype, flags);
            if r < 0 { for m in &mounted { sys::umount(m); } return Err(format!("mount {}: {}", t, sys::strerror(r))); }
            mounted.push(t);
        }
    }
    // without network the lists on the disk may still do (offline repository)
    if tpkg(root, &["update"]) != 0 { eprintln!("invidio: the package lists could not be refreshed, using the ones on the disk"); }
    let mut argv = vec!["install", "-y"];
    argv.extend(need.iter().map(|s| s.as_str()));
    let r = tpkg(root, &argv);
    for m in mounted.iter().rev() { sys::umount(m); }
    if r != 0 { return Err(format!("tpkg could not install: {} (status {})", need.join(" "), r)); }
    let left = missing(root, &need);
    if !left.is_empty() { return Err(format!("still not installed: {}", left.join(" "))); }
    Ok(())
}

// ---------------------------------------------------------------- power of the discrete GPU

/// Switch the spare GPUs on or off; the errors, one per GPU.
/// `deep`: their supply too, where the firmware has a switch for it.
pub fn set_power(gpus: &[&Gpu], on: bool, deep: bool) -> Vec<String> {
    let mut errors = Vec::new();
    for g in gpus {
        let _ = fs::write(&format!("/sys/bus/pci/devices/0000:{}/d3cold_allowed", g.addr), if deep { b"1" } else { b"0" });
        if !on && g.driver != "none" { errors.push(format!("{} {}: in use by the {} driver", g.addr, g.label(), g.driver)); continue; }
        match fs::write(&format!("/sys/bus/pci/devices/0000:{}/power/control", g.addr), if on { b"on" } else { b"auto" }) {
            Ok(()) => println!("{} {}: {}", g.addr, g.label(), if on { "powered on" } else { "powered off" }),
            Err(e) => errors.push(format!("{} {}: cannot change the power state: {}", g.addr, g.label(), sys::strerror(e))),
        }
    }
    errors
}

/// What the kernel said when an NVIDIA GPU did not start (by its address).
pub fn failure(g: &Gpu) -> Option<String> {
    let t = fs::read_to_string(&format!("/proc/driver/nvidia/gpus/0000:{}/failure", g.addr)).ok()?;
    // the first error is the cause, the last names the place ("state:" is for bug reports)
    let l: Vec<&str> = t.lines().map(|l| l.trim_start_matches("NVRM: ")).filter(|l| !l.is_empty() && !l.starts_with("state:")).collect();
    match l.len() { 0 => None, 1 => Some(l[0].to_string()), n => Some(format!("{}; {}", l[0], l[n - 1])) }
}

/// Load the kernel's NVIDIA driver and start the GPU: what is wrong shows
/// now, not in the first program that wants to draw.
fn start_nvidia(d: &Driver, hw: &Hardware) -> Result<(), String> {
    let before = fs::read_to_string("/proc/modules").unwrap_or_default();
    let was = |n: &str| before.lines().any(|l| l.split(' ').next() == Some(n));
    if was("nvidia") {
        let closed = d.packages.iter().any(|p| p == "nvidia-kernel-closed");
        if closed != was("nvidia-object") { println!("The kernel runs the other NVIDIA driver: this one is used after a restart."); return Ok(()); }
    } else if let Err(e) = fs::write("/proc/sys/kernel/kmod_load", b"@gfx") {
        return Err(format!("the kernel did not load the driver: {} (why: dmesg | grep -E 'kmod|nvidia|gpu')", sys::strerror(e)));
    }
    let list = fs::read_dir("/proc/driver/nvidia/gpus").unwrap_or_default();
    if list.is_empty() { return Err(String::from("the kernel's driver found no GPU it can run (why: dmesg | grep -E 'kmod|nvidia|gpu')")); }
    for e in &list {
        let info = fs::read_to_string(&format!("/proc/driver/nvidia/gpus/{}/information", e.name)).unwrap_or_default();
        let minor = info.lines().find_map(|l| l.strip_prefix("Device Minor:").map(|v| v.trim().to_string())).unwrap_or(String::from("0"));
        println!("Starting the GPU {} ...", e.name);
        tnu::io::flush();
        let fd = sys::open(&format!("/dev/nvidia{}", minor), sys::O_RDWR, 0);
        // (opening it starts it; a file is handed out even if that failed)
        let why = hw.gpus.iter().find(|g| e.name.ends_with(&g.addr)).and_then(failure);
        if fd >= 0 { sys::close(fd as i32); }
        if let Some(w) = why {
            let other = if d.id == "nvidia" { "nvidia-open" } else { "nvidia" };
            return Err(format!("the GPU {} did not start: {}\n  The other driver may do better: sudo invidio setup --driver {}\n  For a bug report: restart, choose Edit in the boot menu, add nvdebug, then sudo invidio report --file", e.name, w, other));
        }
        if fd < 0 { return Err(format!("/dev/nvidia{}: {}", minor, sys::strerror(fd))); }
        println!("The GPU {} runs.", e.name);
    }
    Ok(())
}

/// Whether `dgpu=off` would take the GPU away from the driver that runs it.
fn needs_spare(d: &Driver, hw: &Hardware) -> bool {
    !d.kernel.is_empty() && hw.gpus.iter().filter(|g| d.covers(g)).all(|g| g.is_spare())
}

// ---------------------------------------------------------------- setup

pub struct Options { pub driver: String, pub dgpu: Option<bool>, pub root: String, pub packages: bool, pub yes: bool, pub dry: bool }

pub fn setup(reg: &[Driver], hw: &Hardware, o: &Options) -> Result<(), String> {
    // everything is checked before anything changes
    // `auto` takes the setting away: every boot then uses what the kernel runs
    let auto = if o.driver == "auto" { automatic(reg, hw) } else { None };
    let d = match &auto {
        Some(s) => s.driver,
        None => registry::verify(reg, hw, &o.driver).map_err(|e| format!("driver '{}' cannot be set up: {}", o.driver, e))?,
    };
    let spare: Vec<&Gpu> = hw.gpus.iter().filter(|g| g.is_spare()).collect();
    let mut dgpu = o.dgpu;
    if dgpu.is_some() && spare.is_empty() {
        println!("No discrete GPU besides the one of the display: the dgpu setting is left out.");
        dgpu = None;
    } else if dgpu == Some(false) && spare.iter().all(|g| g.power == "?") {
        println!("The discrete GPU has no PCI power management and stays on: the dgpu setting is left out.");
        dgpu = None;
    } else if dgpu.is_none() && matches!(conf_get(&o.root, "dgpu").as_deref(), Some("off" | "deep")) && needs_spare(d, hw) {
        // (asking for its driver is asking for the GPU)
        dgpu = Some(true);
    }
    let off = dgpu.unwrap_or(!matches!(conf_get(&o.root, "dgpu").as_deref(), Some("off" | "deep"))) == false;
    if off && !spare.is_empty() && needs_spare(d, hw) { return Err(format!("driver '{}' runs the discrete GPU, which cannot be powered off (use --dgpu on)", d.id)); }
    if !o.root.is_empty() && !fs::is_dir(&o.root) { return Err(format!("{}: not a directory", o.root)); }
    let etc = format!("{}/etc", o.root);
    // an absolute link in there would lead back to the running system
    if sys::lstat(&etc).map_or(false, |s| !s.is_dir()) { return Err(format!("{}: not a directory", etc)); }
    let need = if o.packages { missing(&o.root, &d.packages_for(hw)) } else { Vec::new() };
    if !need.is_empty() && !o.root.is_empty() && !fs::exists(&format!("{}/usr/bin/tpkg", o.root)) { return Err(format!("{}: no FreeTNU system to install packages in (use --no-packages)", o.root)); }

    // the second GPU of a laptop: its driver is installed next to the one of
    // the display, which the desktop goes on using
    let side = auto.is_none() && d.kernel == "nvidia" && needs_spare(d, hw);
    match &auto {
        Some(s) => println!("Driver:   automatic; now {} ({}): {}", d.id, d.title, s.why),
        None => println!("Driver:   {} ({})", d.id, d.title),
    }
    if let Some(on) = dgpu { println!("Discrete GPU: {} at every boot", if on { "on" } else { "powered off" }); }
    if !need.is_empty() { println!("Packages: {}", need.join(" ")); }
    if side { println!("The desktop stays on the GPU of the display; `nvidia-run PROGRAM` uses this one."); }
    println!("Settings: {}{}", o.root, CONF);
    if o.dry { println!("Nothing was changed (--dry-run)."); return Ok(()); }
    if sys::geteuid() != 0 { return Err(String::from("run as root (sudo invidio setup ...)")); }
    if !o.yes {
        print!("Continue? [y/N] ");
        tnu::io::flush();
        if !matches!(tnu::io::read_line_stdin().as_deref().map(str::trim), Some("y" | "Y" | "yes")) { return Err(String::from("cancelled, nothing was changed")); }
    }
    install_packages(&o.root, &need)?;
    let wrong: Vec<&str> = d.conflicts.iter().filter(|p| fs::exists(&format!("{}/var/tpkg/installed/{}/manifest", o.root, p))).map(|s| s.as_str()).collect();
    if o.packages && !wrong.is_empty() {
        let mut argv = vec!["remove", "-y"];
        argv.extend(&wrong);
        if tpkg(&o.root, &argv) != 0 { return Err(format!("tpkg could not remove {}", wrong.join(" "))); }
    }
    fs::mkdir_p(&etc, 0o755).map_err(|e| format!("{}: {}", etc, sys::strerror(e)))?;
    let mut set = Vec::new();
    if !side { set.push(("driver", if auto.is_some() { None } else { Some(d.id.as_str()) })); }
    if let Some(on) = dgpu { set.push(("dgpu", Some(if on { "on" } else { "off" }))); } else if spare.is_empty() { set.push(("dgpu", None)); }
    conf_set(&o.root, &set)?;
    if o.root.is_empty() {
        let why = auto.as_ref().map_or(format!("driver={} in {}", d.id, CONF), |s| s.why.clone());
        if !side { activate(d, &why, None)?; }
        if auto.is_none() && d.kernel == "nvidia" { start_nvidia(d, hw)?; }
        if let Some(on) = dgpu { let e = set_power(&spare, on, false); if !e.is_empty() { return Err(format!("the settings are saved, but {}", e.join("; "))); } }
    }
    println!("Done.{}", if o.root.is_empty() { " Graphical sessions use it from the next login." } else { "" });
    Ok(())
}

// ---------------------------------------------------------------- boot

/// Make `d` the driver of the graphical sessions started from now on.
fn activate(d: &Driver, why: &str, problem: Option<&str>) -> Result<(), String> {
    fs::mkdir_p(RUN, 0o755).map_err(|e| format!("{}: {}", RUN, sys::strerror(e)))?;
    let env: String = d.env.iter().map(|e| format!("export {}\n", e)).collect();
    write_atomic(&format!("{}/env.sh", RUN), &format!("# {}: written by invidio\n{}", d.id, env))?;
    write_atomic(&format!("{}/active", RUN), &format!("driver={}\nreason={}\n{}", d.id, why.replace('\n', " "), problem.map(|p| format!("problem={}\n", p.replace('\n', " "))).unwrap_or_default()))
}

/// The driver graphical sessions get, and why.
pub struct Selection<'a> {
    pub driver: &'a Driver,
    pub why: String,
    /// set when this is not what was asked for
    pub problem: Option<String>,
}

/// `gfx.render=software` on the kernel command line: the GPU driver may run
/// (resolution, outputs, brightness) but programs render on the CPU. For a
/// machine whose driver sets modes correctly and draws wrongly.
pub fn render_option() -> Option<String> {
    fs::read_to_string("/proc/cmdline").ok()?.split_whitespace().find_map(|a| a.strip_prefix("gfx.render=").map(String::from))
}

/// Which driver's settings the sessions of the system in `root` use on this
/// hardware. In this order:
///  1. a safe-graphics boot and `gfx.render=software`: software rendering;
///  2. `driver=ID` of invidio.conf, if it is usable (if not: software, and
///     the problem is reported);
///  3. nothing configured, or `driver=auto`: the registry's driver for the
///     kernel driver that runs the GPU the picture comes from; software
///     rendering when that is the firmware framebuffer.
pub fn select<'a>(reg: &'a [Driver], hw: &Hardware, root: &str, render: Option<&str>) -> Option<Selection<'a>> {
    let software = reg.iter().find(|d| d.id == SOFTWARE)?;
    let soft = |why: String, problem: Option<String>| Some(Selection { driver: software, why, problem });
    if hw.policy == "safe" { return soft(String::from("safe graphics boot (gfx=safe): no GPU driver is loaded"), None); }
    match render {
        Some("software") => return soft(String::from("gfx.render=software on the kernel command line"), None),
        Some("auto") | Some("hardware") | None => {}
        Some(v) => return soft(format!("gfx.render={}: expected software or hardware", v), Some(format!("gfx.render={} on the kernel command line is not understood, using software rendering", v))),
    }
    match conf_get(root, "driver").as_deref() {
        None | Some("auto") => {}
        Some(want) => return match registry::verify(reg, hw, want) {
            Ok(d) => Some(Selection { driver: d, why: format!("driver={} in {}", want, CONF), problem: None }),
            Err(e) => soft(format!("driver={} in {} is not usable", want, CONF), Some(format!("driver '{}' is not usable, falling back to software rendering: {}", want, e))),
        },
    }
    automatic(reg, hw)
}

/// Rule 3 of `select`: the choice of a system where nothing is configured.
pub fn automatic<'a>(reg: &'a [Driver], hw: &Hardware) -> Option<Selection<'a>> {
    let software = reg.iter().find(|d| d.id == SOFTWARE)?;
    let soft = |why: String, problem: Option<String>| Some(Selection { driver: software, why, problem });
    let Some(g) = hw.display_gpu() else { return soft(String::from("no display controller found"), None) };
    match registry::running(reg, g) {
        Some(d) => Some(Selection { driver: d, why: format!("the kernel's {} driver runs {} [{}]", d.kernel, g.addr, g.id), problem: None }),
        None if g.driver.is_empty() || g.driver == "none" || g.driver == "simpledrm" => soft(format!("no GPU driver runs {} [{}]: the display is the firmware framebuffer", g.addr, g.id), None),
        // a kernel driver the registry does not know: Mesa cannot be told
        // what to do with it
        None => soft(format!("the kernel's {} driver runs {} [{}], and invidio has no settings for it", g.driver, g.addr, g.id), None),
    }
}

/// The driver in use since boot (or the last setup), and the problem that
/// made invidio fall back to it.
pub fn active() -> Option<(String, Option<String>, Option<String>)> {
    let t = fs::read_to_string(&format!("{}/active", RUN)).ok()?;
    let get = |k: &str| t.lines().find_map(|l| l.strip_prefix(k).map(String::from));
    Some((get("driver=")?, get("reason="), get("problem=")))
}

/// bootd (35-invidio): apply /etc/invidio.conf. Problems go to the service's
/// log and to dmesg; none of them may stop the system from showing a picture.
pub fn boot(reg: &[Driver], hw: &Result<Hardware, String>, brightness: impl Fn(&str) -> Result<(), String>) -> i32 {
    // `problems` make the service fail; `notes` are settings that do not fit
    // this machine (any more), and nothing is wrong with the picture
    let (mut problems, mut notes): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    let none = Hardware::default();
    let hw = match hw { Ok(h) => h, Err(e) => { problems.push(e.clone()); &none } };
    let sel = select(reg, hw, "", render_option().as_deref());
    if let Some(s) = &sel {
        let d = s.driver;
        if let Some(p) = &s.problem { problems.push(p.clone()); }
        println!("driver: {} ({})", d.id, d.title);
        println!("reason: {}", s.why);
        if let Err(e) = activate(d, &s.why, s.problem.as_deref()) { problems.push(e); }
        let spare: Vec<&Gpu> = hw.gpus.iter().filter(|g| g.is_spare()).collect();
        match conf_get("", "dgpu").as_deref() {
            None => {}
            Some("off" | "deep") if !spare.is_empty() && needs_spare(d, hw) => notes.push(format!("dgpu=off ignored: driver '{}' runs the discrete GPU", d.id)),
            Some(v @ ("on" | "off" | "deep")) => notes.extend(set_power(&spare, v == "on", v == "deep")),
            Some(v) => notes.push(format!("{}: dgpu={}: expected on, off or deep", CONF, v)),
        }
    }
    if let Some(v) = conf_get("", "brightness") { if let Err(e) = brightness(&v) { notes.push(format!("brightness={}: {}", v, e)); } }
    for p in notes.iter().chain(&problems) {
        eprintln!("invidio: {}", p);
        let _ = fs::write("/dev/kmsg", format!("invidio: {}\n", p).as_bytes());
    }
    if problems.is_empty() { 0 } else { 1 }
}

/// `invidio check`: is the configured driver usable? Missing packages are
/// named but do not count: a text console works without them.
pub fn check(reg: &[Driver], hw: &Hardware, root: &str) -> i32 {
    let conf = conf_get(root, "driver").filter(|c| c != "auto");
    // nothing configured: whatever the kernel runs is used, and that is
    // usable by definition
    let auto = if conf.is_none() { select(reg, hw, root, None).map(|s| s.driver.id.clone()) } else { None };
    let id = conf.as_deref().or(auto.as_deref()).unwrap_or(SOFTWARE);
    match registry::verify(reg, hw, id) {
        Ok(d) => {
            println!("Driver '{}' is usable: {}{}", d.id, d.title, if conf.is_none() { " (chosen automatically, none is configured)" } else { "" });
            let m = missing(root, &d.packages_for(hw));
            if !m.is_empty() { println!("Not installed, needed by OpenGL and Vulkan programs: {} (sudo invidio install)", m.join(" ")); }
            0
        }
        Err(e) => {
            println!("Driver '{}' is not usable: {}", id, e);
            println!("Software rendering is used in its place. To choose another: sudo invidio setup --driver ID");
            1
        }
    }
}
