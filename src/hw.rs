//! What is in the machine: the kernel's /proc/driver/gpu, completed with the
//! names and classes of data/gpus.tbl.
use tnu::fs;
use tnu::prelude::*;

pub const PROC: &str = "/proc/driver/gpu";
const TABLE: &str = include_str!("../data/gpus.tbl");

#[derive(Clone, Copy, PartialEq)]
pub enum Class { Integrated, Discrete, Virtual }

pub struct Gpu {
    pub addr: String,
    pub vendor: String,
    pub id: String,
    pub ven: u16,
    pub dev: u16,
    pub name: String,
    pub class: Class,
    /// the GPU the firmware lit the display with
    pub boot: bool,
    pub power: String,
    /// the kernel driver bound to it ("none": nobody uses it)
    pub driver: String,
    /// NVIDIA on Linux, as information: driver branch, open kernel modules (yes, no, only)
    pub branch: &'static str,
    pub open: &'static str,
}

impl Gpu {
    /// A discrete GPU that does not light the display (Optimus laptops): the
    /// one `dgpu=` and `invidio power` are about.
    pub fn is_spare(&self) -> bool { self.class == Class::Discrete && !self.boot }
    /// Vendor and name, without saying "QEMU QEMU standard VGA"
    pub fn label(&self) -> String {
        let v = self.vendor.to_ascii_uppercase();
        if v == "OTHER" || self.name.to_ascii_uppercase().starts_with(&v) { self.name.clone() } else { format!("{} {}", v, self.name) }
    }
    pub fn class_name(&self) -> &'static str { match self.class { Class::Integrated => "integrated", Class::Discrete => "discrete", Class::Virtual => "virtual" } }
}

#[derive(Default)]
pub struct Hardware {
    pub gpus: Vec<Gpu>,
    pub backlight: Vec<(String, String)>,
    pub notes: Vec<String>,
    /// display drivers this kernel has (its `drivers:` line and every `driver=`)
    pub drivers: Vec<String>,
    /// what the kernel command line asked for: "auto", "safe" (no GPU driver
    /// is loaded) or "force NAME"; empty with kernels that do not say
    pub policy: String,
}

impl Hardware {
    /// The GPU the picture comes from: the one the firmware lit the display
    /// with, or the only one.
    pub fn display_gpu(&self) -> Option<&Gpu> {
        self.gpus.iter().find(|g| g.boot).or(if self.gpus.len() == 1 { self.gpus.first() } else { None })
    }
    pub fn backlight_method(&self) -> Option<&str> {
        self.backlight.iter().find(|(k, _)| k == "method").map(|(_, v)| v.as_str()).filter(|v| *v != "none")
    }
}

/// `first-last` or a single id, hexadecimal.
pub fn id_range(s: &str) -> Option<(u16, u16)> {
    let (a, b) = s.split_once('-').unwrap_or((s, s));
    let (a, b) = (u16::from_str_radix(a.trim(), 16).ok()?, u16::from_str_radix(b.trim(), 16).ok()?);
    if a <= b { Some((a, b)) } else { None }
}

/// The table's line for a PCI id: class, name, Linux branch, open modules.
fn lookup(ven: u16, dev: u16) -> Option<(Class, &'static str, &'static str, &'static str)> {
    TABLE.lines().filter(|l| !l.starts_with('#')).find_map(|l| {
        let mut f = l.split('|');
        let v = u16::from_str_radix(f.next()?, 16).ok()?;
        let (a, b) = id_range(f.next()?)?;
        if v != ven || dev < a || dev > b { return None; }
        let class = match f.next()? { "integrated" => Class::Integrated, "virtual" => Class::Virtual, _ => Class::Discrete };
        Some((class, f.next()?, f.next().unwrap_or(""), f.next().unwrap_or("")))
    })
}

/// Vendors the kernel reports as "other".
fn vendor_name(ven: u16) -> Option<&'static str> {
    Some(match ven { 0x1A03 => "aspeed", 0x102B => "matrox", 0x80EE => "virtualbox", 0x1B36 => "redhat", 0x1013 => "cirrus", 0x1414 => "microsoft", _ => return None })
}

/// The `key=value` and `key="value"` fields of a report line.
fn fields(line: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(p) = rest.find('=') {
        let key = rest[..p].rsplit(' ').next().unwrap_or("").to_string();
        let after = &rest[p + 1..];
        let (val, next) = if let Some(q) = after.strip_prefix('"') {
            let e = q.find('"').unwrap_or(q.len());
            (&q[..e], &q[(e + 1).min(q.len())..])
        } else {
            let e = after.find(' ').unwrap_or(after.len());
            (&after[..e], &after[e..])
        };
        out.push((key, val.to_string()));
        rest = next;
    }
    out
}

fn gpu(line: &str) -> Gpu {
    let f = fields(line);
    let get = |k: &str| f.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone()).unwrap_or_default();
    let id = get("id");
    let (ven, dev) = id.split_once(':').map(|(a, b)| (u16::from_str_radix(a, 16).unwrap_or(0), u16::from_str_radix(b, 16).unwrap_or(0))).unwrap_or((0, 0));
    let addr = line.split_whitespace().next().unwrap_or("").to_string();
    let family = get("family");
    let (class, name, branch, open) = match lookup(ven, dev) {
        Some((c, n, b, o)) => (c, n.to_string(), b, o),
        // not in the table: graphics inside the processor sit on bus 0
        None => (if addr.starts_with("00:") && matches!(ven, 0x8086 | 0x1002) { Class::Integrated } else { Class::Discrete },
                 if family.is_empty() { String::from("display controller") } else { family }, "", ""),
    };
    let vendor = get("vendor");
    let vendor = if vendor.is_empty() || vendor == "other" { vendor_name(ven).map(String::from).unwrap_or(String::from("other")) } else { vendor };
    Gpu { addr, vendor, id, ven, dev, name, class, boot: get("boot_display") == "1", power: get("power"), driver: get("driver"), branch, open }
}

pub fn parse(text: &str) -> Hardware {
    let mut hw = Hardware::default();
    for l in text.lines() {
        if let Some(r) = l.strip_prefix("gpu: ") { hw.gpus.push(gpu(r)); }
        else if let Some(r) = l.strip_prefix("drivers:") { hw.drivers.extend(r.split_whitespace().map(String::from)); }
        else if let Some(r) = l.strip_prefix("backlight: ") { hw.backlight = fields(r); }
        else if let Some(r) = l.strip_prefix("policy:") { hw.policy = r.trim().to_string(); }
        else if !l.trim().is_empty() && !l.starts_with('#') { hw.notes.push(l.to_string()); }
    }
    // kernels before the drivers: line only tell what is bound
    for g in &hw.gpus {
        if !g.driver.is_empty() && g.driver != "none" && !hw.drivers.contains(&g.driver) { hw.drivers.push(g.driver.clone()); }
    }
    hw
}

/// Read the kernel's report, or `file` in its place (--proc-file).
pub fn detect(file: Option<&str>) -> Result<Hardware, String> {
    let p = file.unwrap_or(PROC);
    match fs::read_to_string(p) {
        Ok(t) => Ok(parse(&t)),
        Err(_) if file.is_none() => Err(String::from("this kernel has no /proc/driver/gpu: update FreeTNU")),
        Err(e) => Err(format!("{}: {}", p, tnu::sys::strerror(e))),
    }
}
