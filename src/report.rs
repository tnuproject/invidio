//! `invidio report`: what a developer needs to see of a machine they do not
//! have. Without options a few lines for a bug report; with `--file` the
//! whole picture in one text file: hardware, the driver chosen and why, the
//! DRM devices and their outputs, driver images, firmware, packages, session
//! logs and the kernel's messages.
//!
//! The file is meant for the case where graphics do not work, so it is also
//! put where it can be reached from another computer: a FreeTNU USB stick has
//! a small FAT partition (the one the firmware boots from), and the report is
//! written there as FREETNU-REPORT.TXT.
use crate::hw::{self, Hardware};
use crate::registry::Driver;
use crate::setup;
use tnu::prelude::*;
use tnu::{fs, sys};

/// Name on the stick: 8.3 would not be needed, but every system shows it whole.
pub const STICK_NAME: &str = "FREETNU-REPORT.TXT";
/// Volume name of FreeTNU's ISO images (tools/mkiso.sh)
const LIVE_VOLUME: &[u8] = b"FREETNU_LIVE";

fn section(out: &mut String, title: &str) { out.push_str(&format!("\n== {}\n", title)); }

/// A file's text; a missing one is said, not skipped: that it is missing is
/// often the finding.
fn file(out: &mut String, path: &str) {
    match fs::read_to_string(path) {
        Ok(t) if t.trim().is_empty() => out.push_str(&format!("{}: empty\n", path)),
        Ok(t) => { out.push_str(t.trim_end()); out.push('\n'); }
        Err(e) => out.push_str(&format!("{}: {}\n", path, sys::strerror(e))),
    }
}

fn named(out: &mut String, path: &str) {
    out.push_str(&format!("--- {}\n", path));
    file(out, path);
}

fn word(path: &str) -> String { fs::read_to_string(path).map(|t| t.trim().to_string()).unwrap_or(String::from("?")) }

fn names(dir: &str) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir).unwrap_or_default().into_iter().map(|e| e.name).collect();
    v.sort();
    v
}

/// The last `n` lines of a log.
fn tail(out: &mut String, path: &str, n: usize) {
    let Ok(t) = fs::read_to_string(path) else { return };
    let lines: Vec<&str> = t.lines().collect();
    out.push_str(&format!("--- {} ({} lines{})\n", path, lines.len(), if lines.len() > n { format!(", the last {}", n) } else { String::new() }));
    for l in &lines[lines.len().saturating_sub(n)..] { out.push_str(l); out.push('\n'); }
}

/// The lines of the short report (`invidio report`).
pub fn short(hw_file: Option<&str>) -> String {
    let p = hw_file.unwrap_or(hw::PROC);
    let mut out = fs::read_to_string(p).unwrap_or_else(|e| format!("{}: {}\n", p, sys::strerror(e)));
    if hw_file.is_some() { return out; }
    // class 03 (display controllers) and everything from NVIDIA (audio, USB-C)
    for l in fs::read_to_string("/proc/pci").unwrap_or_default().lines() {
        if l.contains(" 03") || l.contains("10de:") { out.push_str(&format!("pci: {}\n", l)); }
    }
    let u = sys::uname();
    out.push_str(&format!("kernel: {} {}\n", u.sysname, u.release));
    out.push_str(&format!("invidio: {}\n", crate::VERSION));
    out.push_str(&fs::read_to_string(setup::CONF).unwrap_or_default());
    out
}

fn drm(out: &mut String) {
    let class = "/sys/class/drm";
    let all = names(class);
    if all.is_empty() { out.push_str("/sys/class/drm: no entries\n"); }
    for n in &all {
        let p = format!("{}/{}", class, n);
        if n == "version" { out.push_str(&format!("version: {}\n", word(&p))); continue; }
        out.push_str(&format!("{} -> {}\n", n, sys::readlink(&p).unwrap_or(String::from("?"))));
        if n.contains('-') {
            // an output
            let modes = fs::read_to_string(&format!("{}/modes", p)).unwrap_or_default();
            let modes: Vec<&str> = modes.lines().collect();
            out.push_str(&format!("    status={} enabled={} modes={}{}\n", word(&format!("{}/status", p)), word(&format!("{}/enabled", p)), modes.len(),
                if modes.is_empty() { String::new() } else { format!(" ({}{})", modes[..modes.len().min(6)].join(" "), if modes.len() > 6 { " ..." } else { "" }) }));
            let edid = fs::read(&format!("{}/edid", p)).unwrap_or_default();
            if !edid.is_empty() {
                out.push_str(&format!("    edid ({} bytes):", edid.len()));
                for (i, b) in edid.iter().enumerate() { if i % 32 == 0 { out.push_str("\n      "); } out.push_str(&format!("{:02x}", b)); }
                out.push('\n');
            }
        } else {
            let d = format!("{}/device", p);
            let uevent = fs::read_to_string(&format!("{}/uevent", d)).unwrap_or_default();
            let driver = uevent.lines().find_map(|l| l.strip_prefix("DRIVER=")).unwrap_or("?").to_string();
            out.push_str(&format!("    dev={} bus={} driver={}", word(&format!("{}/dev", p)), sys::readlink(&format!("{}/subsystem", d)).map(|s| fs::basename(&s).to_string()).unwrap_or(String::from("?")), driver));
            if fs::exists(&format!("{}/vendor", d)) { out.push_str(&format!(" id={}:{} boot_vga={}", word(&format!("{}/vendor", d)), word(&format!("{}/device", d)), word(&format!("{}/boot_vga", d)))); }
            out.push('\n');
        }
    }
    out.push_str("--- /dev/dri\n");
    for n in names("/dev/dri") {
        match sys::stat(&format!("/dev/dri/{}", n)) {
            Ok(s) => out.push_str(&format!("{} mode={:o} uid={} gid={} rdev={}:{}\n", n, s.mode & 0o7777, s.uid, s.gid, (s.rdev >> 8) & 0xfff, s.rdev & 0xff)),
            Err(e) => out.push_str(&format!("{}: {}\n", n, sys::strerror(e))),
        }
    }
    for n in names("/sys/class/backlight") {
        let p = format!("/sys/class/backlight/{}", n);
        out.push_str(&format!("backlight {}: {} of {}\n", n, word(&format!("{}/brightness", p)), word(&format!("{}/max_brightness", p))));
    }
}

fn listing(out: &mut String, dir: &str) {
    let v = names(dir);
    if v.is_empty() { out.push_str(&format!("{}: nothing there\n", dir)); return; }
    for n in v {
        let p = format!("{}/{}", dir, n);
        match sys::stat(&p) {
            Ok(s) if s.is_dir() => out.push_str(&format!("{}/: {} files\n", p, names(&p).len())),
            Ok(s) => out.push_str(&format!("{}: {} bytes, mode {:o}, uid {}\n", p, s.size, s.mode & 0o7777, s.uid)),
            Err(e) => out.push_str(&format!("{}: {}\n", p, sys::strerror(e))),
        }
    }
}

/// Installed packages that decide how pictures are made.
fn packages(out: &mut String) {
    const WANTED: [&str; 14] = ["mesa", "libdrm", "vulkan", "linux-firmware", "libva", "intel-media", "kwin", "wayland", "libinput", "sddm", "plasma-workspace", "qt6-qtwayland", "xwayland", "libgbm"];
    let dir = "/var/tpkg/installed";
    let mut any = false;
    for n in names(dir) {
        if !WANTED.iter().any(|w| n.starts_with(w)) { continue; }
        let m = fs::read_to_string(&format!("{}/{}/manifest", dir, n)).unwrap_or_default();
        out.push_str(&format!("{} {}\n", n, m.lines().find_map(|l| l.strip_prefix("Version: ")).unwrap_or("?")));
        any = true;
    }
    if !any { out.push_str("none of the graphics packages is installed\n"); }
    let gallium: Vec<String> = names("/usr/lib").into_iter().filter(|n| n.starts_with("libgallium")).collect();
    out.push_str(&format!("Mesa drivers: {}\n", if gallium.is_empty() { String::from("no /usr/lib/libgallium*") } else { gallium.join(" ") }));
    let icd: Vec<String> = names("/usr/share/vulkan/icd.d");
    out.push_str(&format!("Vulkan drivers: {}\n", if icd.is_empty() { String::from("none") } else { icd.join(" ") }));
}

/// Everything, as text.
pub fn bundle(reg: &[Driver], hw: &Result<Hardware, String>) -> String {
    let mut out = String::new();
    out.push_str(&format!("FreeTNU graphics report (invidio {})\n", crate::VERSION));
    let t = tnu::time::gmtime(tnu::time::now());
    out.push_str(&format!("written: {:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC\n", t.year, t.month, t.day, t.hour, t.min, t.sec));
    out.push_str("This file lists the hardware of this machine and the kernel's messages since it\n");
    out.push_str("started. It can contain serial numbers, network addresses and user names: read\n");
    out.push_str("it before you send it to somebody.\n");

    section(&mut out, "system");
    let os = fs::read_to_string("/etc/os-release").unwrap_or_default();
    out.push_str(&format!("system: {}\n", os.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).unwrap_or("?").trim_matches('"')));
    let u = sys::uname();
    out.push_str(&format!("kernel: {} {} {} {}\n", u.sysname, u.release, u.version, u.machine));
    out.push_str(&format!("command line: {}\n", word("/proc/cmdline")));
    for (k, p) in [("maker", "sys_vendor"), ("model", "product_name"), ("board", "board_name"), ("firmware", "bios_version")] {
        let p = format!("/sys/class/dmi/id/{}", p);
        if fs::exists(&p) { out.push_str(&format!("{}: {}\n", k, word(&p))); }
    }
    out.push_str(&format!("memory: {}\n", fs::read_to_string("/proc/meminfo").unwrap_or_default().lines().next().unwrap_or("?")));

    section(&mut out, "GPUs (/proc/driver/gpu)");
    file(&mut out, hw::PROC);

    section(&mut out, "PCI devices (/proc/pci)");
    file(&mut out, "/proc/pci");

    section(&mut out, "driver for graphical sessions");
    named(&mut out, setup::CONF);
    named(&mut out, "/run/invidio/active");
    named(&mut out, "/run/invidio/env.sh");
    match hw {
        Ok(h) => match setup::select(reg, h, "", setup::render_option().as_deref()) {
            Some(s) => out.push_str(&format!("--- a boot now would choose\ndriver={}\nreason={}\n{}", s.driver.id, s.why, s.problem.map(|p| format!("problem={}\n", p)).unwrap_or_default())),
            None => out.push_str("--- the driver registry has no software renderer\n"),
        },
        Err(e) => out.push_str(&format!("--- hardware: {}\n", e)),
    }
    out.push_str("--- this process\n");
    for k in ["XDG_SESSION_TYPE", "WAYLAND_DISPLAY", "DISPLAY", "KWIN_COMPOSE", "LIBGL_ALWAYS_SOFTWARE", "QT_QUICK_BACKEND", "MESA_LOADER_DRIVER_OVERRIDE", "GALLIUM_DRIVER"] {
        if let Some(v) = tnu::env::var(k) { out.push_str(&format!("{}={}\n", k, v)); }
    }

    section(&mut out, "DRM devices (/sys/class/drm)");
    drm(&mut out);

    section(&mut out, "driver images (/lib/modules/freetnu)");
    listing(&mut out, "/lib/modules/freetnu");

    section(&mut out, "firmware (/lib/firmware)");
    listing(&mut out, "/lib/firmware");

    section(&mut out, "packages");
    packages(&mut out);

    section(&mut out, "logs");
    for n in names("/var/log/bootd") {
        if ["invidio", "gfx", "sddm", "display", "seat", "dbus"].iter().any(|w| n.contains(w)) { tail(&mut out, &format!("/var/log/bootd/{}", n), 60); }
    }
    tail(&mut out, "/var/log/sddm.log", 80);
    let mut homes: Vec<String> = names("/home").into_iter().map(|n| format!("/home/{}", n)).collect();
    homes.push(String::from("/root"));
    homes.push(String::from("/var/lib/sddm"));
    for h in homes {
        tail(&mut out, &format!("{}/.local/share/sddm/wayland-session.log", h), 120);
        tail(&mut out, &format!("{}/.local/share/sddm/xorg-session.log", h), 60);
    }

    section(&mut out, "kernel messages");
    out.push_str(String::from_utf8_lossy(&sys::dmesg()).trim_end());
    out.push('\n');
    out
}

// ---------------------------------------------------------------- the stick

fn read_at(dev: &str, off: i64, buf: &mut [u8]) -> bool {
    let fd = sys::open(dev, sys::O_RDONLY, 0);
    if fd < 0 { return false; }
    let ok = sys::lseek(fd as i32, off, 0) == off && sys::read(fd as i32, buf) == buf.len() as i64;
    sys::close(fd as i32);
    ok
}

/// The FAT partition of a FreeTNU USB stick, if one is plugged in: a disk
/// that carries FreeTNU's ISO image (an ISO 9660 volume called FREETNU_LIVE
/// at the start of the whole disk) and, among its partitions, the FAT file
/// system the firmware boots from. Nothing else is written to: not a FAT
/// partition of an internal disk, not another stick.
pub fn stick_partition() -> Option<String> {
    let table = fs::read_to_string("/proc/partitions").ok()?;
    let all: Vec<&str> = table.lines().skip(1).filter_map(|l| l.split_whitespace().nth(3)).collect();
    for disk in &all {
        let mut vd = [0u8; 80];
        if !read_at(&format!("/dev/{}", disk), 32768, &mut vd) { continue; }
        if &vd[1..6] != b"CD001" || !vd[40..72].starts_with(LIVE_VOLUME) { continue; }
        for part in all.iter().filter(|p| p.len() > disk.len() && p.starts_with(disk)) {
            let mut s = [0u8; 512];
            if !read_at(&format!("/dev/{}", part), 0, &mut s) { continue; }
            if s[510] == 0x55 && s[511] == 0xAA && (&s[54..57] == b"FAT" || &s[82..87] == b"FAT32") { return Some(format!("/dev/{}", part)); }
        }
    }
    None
}

/// Put `text` on the stick. The partition is mounted for the time of the
/// write only (unless it is mounted already), so the stick can be pulled out
/// as soon as the command is back.
pub fn write_stick(text: &str) -> Result<String, String> {
    let part = stick_partition().ok_or_else(|| String::from("no FreeTNU USB stick with a FAT partition is plugged in"))?;
    let mounts = fs::read_to_string("/proc/mounts").unwrap_or_default();
    let mounted = mounts.lines().find_map(|l| { let mut f = l.split_whitespace(); if f.next() == Some(part.as_str()) { f.next().map(String::from) } else { None } });
    let dir = match &mounted {
        Some(d) => d.clone(),
        None => {
            let d = String::from("/run/invidio/stick");
            fs::mkdir_p(&d, 0o700).map_err(|e| format!("{}: {}", d, sys::strerror(e)))?;
            let r = sys::mount(&part, &d, "vfat", 0);
            if r < 0 { return Err(format!("mounting {}: {}", part, sys::strerror(r))); }
            d
        }
    };
    let path = format!("{}/{}", dir, STICK_NAME);
    let done = (|| {
        // room for the new file while the old one is still there: nothing is
        // removed before the new report is known to fit
        let (bsize, _, free) = sys::statfs(&dir).map_err(|e| format!("{}: {}", dir, sys::strerror(e)))?;
        let old = sys::stat(&path).map(|s| s.size).unwrap_or(0);
        if bsize * free + old < text.len() as u64 + 8192 { return Err(format!("{} has {} bytes free, the report needs {}", part, bsize * free, text.len())); }
        fs::write(&path, text.as_bytes()).map_err(|e| format!("{}: {}", path, sys::strerror(e)))
    })();
    sys::sync();
    if mounted.is_none() {
        let r = sys::umount(&dir);
        if r < 0 && done.is_ok() { return Err(format!("the report is written, but unmounting {} failed: {} (run 'sync' before removing the stick)", part, sys::strerror(r))); }
    }
    done.map(|()| format!("{} on {}", STICK_NAME, part))
}

/// `invidio report --file [PATH]`. With a path: that file and nothing else.
/// Without: /var/log/invidio-report-DATE.txt and the stick, if there is one.
pub fn write(reg: &[Driver], hw: &Result<Hardware, String>, path: Option<&str>) -> i32 {
    let text = bundle(reg, hw);
    if let Some(p) = path {
        return match fs::write(p, text.as_bytes()) {
            Ok(()) => { println!("Report written to {} ({} bytes).", p, text.len()); 0 }
            Err(e) => crate::fail(&format!("{}: {}", p, sys::strerror(e))),
        };
    }
    let t = tnu::time::gmtime(tnu::time::now());
    let p = format!("/var/log/invidio-report-{:04}{:02}{:02}-{:02}{:02}{:02}.txt", t.year, t.month, t.day, t.hour, t.min, t.sec);
    let mut status = 0;
    match fs::write_mode(&p, text.as_bytes(), 0o600) {
        Ok(()) => println!("Report written to {} ({} bytes).", p, text.len()),
        Err(e) => status = crate::fail(&format!("{}: {} (the report holds the kernel's messages: run as root)", p, sys::strerror(e))),
    }
    match write_stick(&text) {
        Ok(what) => println!("Also written to the USB stick: {}. Open it on another computer.", what),
        Err(e) => println!("Not copied to a USB stick: {}.", e),
    }
    status
}
