//! The driver registry: which drivers exist, for which GPUs, and what each
//! needs. The files of data/drivers.d are built in; files in
//! /usr/share/invidio/drivers.d and /etc/invidio/drivers.d add drivers or
//! replace one with the same id, so a new kernel driver needs no change here
//! or in the installers. The format is described in README.md.
use crate::hw::{self, Gpu, Hardware};
use tnu::fs;
use tnu::prelude::*;

/// Always present and always usable: what everything falls back to.
pub const SOFTWARE: &str = "software";

const BUILTIN: &[(&str, &str)] = &[
    ("software.conf", include_str!("../data/drivers.d/software.conf")),
    ("i915.conf", include_str!("../data/drivers.d/i915.conf")),
    ("xe.conf", include_str!("../data/drivers.d/xe.conf")),
    ("amdgpu.conf", include_str!("../data/drivers.d/amdgpu.conf")),
    ("radeon.conf", include_str!("../data/drivers.d/radeon.conf")),
    ("nouveau.conf", include_str!("../data/drivers.d/nouveau.conf")),
    ("nvidia.conf", include_str!("../data/drivers.d/nvidia.conf")),
    ("nvidia-open.conf", include_str!("../data/drivers.d/nvidia-open.conf")),
];
const DIRS: [&str; 2] = ["/usr/share/invidio/drivers.d", "/etc/invidio/drivers.d"];

#[derive(Clone, Default)]
pub struct Driver {
    pub id: String,
    pub title: String,
    /// vendor and device id range; None is `*`, every GPU
    matches: Vec<Option<(u16, u16, u16)>>,
    /// the kernel driver it needs; empty: none
    pub kernel: String,
    priority: i32,
    pub packages: Vec<String>,
    /// packages that would make the kernel use another driver
    pub conflicts: Vec<String>,
    /// KEY=VALUE for graphical sessions
    pub env: Vec<String>,
    unsupported: String,
}

#[derive(Clone, Copy, PartialEq)]
pub enum State { Recommended, Available, Unsupported }
impl State {
    pub fn name(self) -> &'static str { match self { State::Recommended => "recommended", State::Available => "available", State::Unsupported => "unsupported" } }
}

pub struct Choice<'a> { pub driver: &'a Driver, pub state: State, pub reason: String }

fn word(s: &str, extra: &str) -> bool { !s.is_empty() && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c)) }

fn parse_match(v: &str) -> Option<Option<(u16, u16, u16)>> {
    if v == "*" { return Some(None); }
    let (ven, dev) = v.split_once(':')?;
    let ven = u16::from_str_radix(ven, 16).ok()?;
    let (a, b) = if dev == "*" { (0, 0xFFFF) } else { hw::id_range(dev)? };
    Some(Some((ven, a, b)))
}

/// Strict: a registry file with a mistake is refused as a whole, with the line.
fn parse(text: &str) -> Result<Driver, String> {
    let mut d = Driver::default();
    for (n, l) in text.lines().enumerate() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') { continue; }
        let bad = |what: &str| format!("line {}: {}", n + 1, what);
        let (k, v) = l.split_once('=').ok_or_else(|| bad("expected key=value"))?;
        let v = v.trim();
        match k.trim() {
            "id" => { if !word(v, "-_") { return Err(bad("invalid id")); } d.id = v.to_string(); }
            "title" => d.title = v.replace('\t', " "),
            "match" => d.matches.push(parse_match(v).ok_or_else(|| bad("invalid match (VENDOR:FIRST-LAST, VENDOR:* or *)"))?),
            "kernel" => { if !word(v, "-_") { return Err(bad("invalid kernel driver name")); } d.kernel = v.to_string(); }
            "priority" => d.priority = v.parse().map_err(|_| bad("invalid priority"))?,
            k @ ("packages" | "conflicts") => for p in v.split_whitespace() {
                if !word(p, "-_.+") { return Err(bad("invalid package name")); }
                if k == "packages" { d.packages.push(p.to_string()); } else { d.conflicts.push(p.to_string()); }
            },
            // it ends up in a shell script: no character the shell could interpret
            "env" => {
                let ok = v.split_once('=').map_or(false, |(a, b)| word(a, "_") && !a.starts_with(|c: char| c.is_ascii_digit()) && b.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:,/+".contains(c)));
                if !ok { return Err(bad("invalid env (NAME=VALUE)")); }
                d.env.push(v.to_string());
            }
            "unsupported" => d.unsupported = v.replace('\t', " "),
            k => return Err(bad(&format!("unknown key '{}'", k))),
        }
    }
    if d.id.is_empty() || d.title.is_empty() || d.matches.is_empty() { return Err(String::from("id, title and match are required")); }
    Ok(d)
}

/// Every driver, and what was wrong with the files that were skipped.
pub fn load() -> (Vec<Driver>, Vec<String>) {
    let mut list: Vec<Driver> = Vec::new();
    let mut errors = Vec::new();
    for (name, text) in BUILTIN { if let Err(e) = add(&mut list, text) { errors.push(format!("{}: {}", name, e)); } }
    for dir in DIRS {
        let mut names: Vec<String> = fs::read_dir(dir).unwrap_or_default().into_iter().map(|e| e.name).filter(|n| n.ends_with(".conf") && !n.starts_with('.')).collect();
        names.sort();
        for n in names {
            let p = fs::join(dir, &n);
            let r = fs::read_to_string(&p).map_err(|e| String::from(tnu::sys::strerror(e))).and_then(|t| add(&mut list, &t));
            if let Err(e) = r { errors.push(format!("{}: {} (file ignored)", p, e)); }
        }
    }
    (list, errors)
}

fn add(list: &mut Vec<Driver>, text: &str) -> Result<(), String> {
    let d = parse(text)?;
    // the fallback has to stay usable whatever the files say
    if d.id == SOFTWARE && !(d.kernel.is_empty() && d.matches.contains(&None)) { return Err(format!("'{}' must match * and need no kernel driver", SOFTWARE)); }
    match list.iter_mut().find(|x| x.id == d.id) { Some(x) => *x = d, None => list.push(d) }
    Ok(())
}

impl Driver {
    pub fn covers(&self, g: &Gpu) -> bool {
        self.matches.iter().any(|m| m.map_or(true, |(v, a, b)| g.ven == v && (a..=b).contains(&g.dev)))
    }
    /// Why this kernel cannot run it, if it cannot.
    fn obstacle(&self, hw: &Hardware, g: Option<&Gpu>) -> Option<String> {
        if self.kernel.is_empty() || hw.drivers.contains(&self.kernel) { return None; }
        if self.unsupported.is_empty() { return Some(format!("FreeTNU's kernel has no '{}' driver.", self.kernel)); }
        let branch = g.map_or("", |g| g.branch);
        Some(if branch.is_empty() { self.unsupported.replace(" (branch {branch})", "").replace("{branch}", "unknown") } else { self.unsupported.replace("{branch}", branch) })
    }
    /// The packages for this machine: the driver's, and the backlight tool on laptops.
    pub fn packages_for(&self, hw: &Hardware) -> Vec<String> {
        let mut p = self.packages.clone();
        if !p.is_empty() && hw.backlight_method().is_some() && !p.iter().any(|x| x == "brightnessctl") { p.push(String::from("brightnessctl")); }
        p
    }
}

/// The drivers for one GPU (None: a machine without GPUs), best first.
pub fn choices<'a>(reg: &'a [Driver], hw: &Hardware, g: Option<&Gpu>) -> Vec<Choice<'a>> {
    let mut v: Vec<Choice> = reg.iter().filter(|d| match g { Some(g) => d.covers(g), None => d.id == SOFTWARE })
        .map(|d| match d.obstacle(hw, g) {
            None => Choice { driver: d, state: State::Available, reason: String::new() },
            Some(r) => Choice { driver: d, state: State::Unsupported, reason: r },
        }).collect();
    v.sort_by_key(|c| (c.state == State::Unsupported, -(c.driver.priority as i64)));
    if let Some(c) = v.first_mut().filter(|c| c.state == State::Available) { c.state = State::Recommended; }
    v
}

/// The driver for the kernel driver that runs `g` now, if the registry has
/// one: what an unconfigured system uses.
pub fn running<'a>(reg: &'a [Driver], g: &Gpu) -> Option<&'a Driver> {
    reg.iter().filter(|d| !d.kernel.is_empty() && d.kernel == g.driver && d.covers(g)).max_by_key(|d| d.priority)
}

/// The driver called `id`, if it can run on this machine; otherwise why not.
pub fn verify<'a>(reg: &'a [Driver], hw: &Hardware, id: &str) -> Result<&'a Driver, String> {
    let d = reg.iter().find(|d| d.id == id).ok_or_else(|| format!("there is no driver called '{}' (see: invidio drivers)", id))?;
    if d.id == SOFTWARE { return Ok(d); }
    let mine: Vec<&Gpu> = hw.gpus.iter().filter(|g| d.covers(g)).collect();
    if mine.is_empty() {
        let found: Vec<String> = hw.gpus.iter().map(|g| format!("{} [{}]", g.label(), g.id)).collect();
        return Err(format!("no GPU of this machine uses it (found: {})", if found.is_empty() { String::from("none") } else { found.join(", ") }));
    }
    match d.obstacle(hw, mine.first().copied()) { Some(r) => Err(r), None => Ok(d) }
}
