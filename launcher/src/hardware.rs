//! What this PC has, for the recommended settings: the graphics card with the most memory of
//! its own (DXGI, as the runtime picks it), the PC's memory and its threads.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hardware {
    pub gpu: String,
    pub vendor: Vendor,
    /// The card's own memory, MiB (0: not known).
    pub vram_mb: u64,
    /// The PC's memory, MiB (0: not known).
    pub ram_mb: u64,
    pub threads: usize,
}

impl Hardware {
    /// The GeForce RTX series (20, 30, 40, 50...) from the card's name, if it is one.
    pub fn rtx(&self) -> Option<u32> {
        if self.vendor != Vendor::Nvidia {
            return None;
        }
        let name = self.gpu.to_ascii_uppercase();
        let at = name.find("RTX")? + 3;
        let digits: String = name[at..].trim_start().chars().take_while(char::is_ascii_digit).collect();
        // "RTX 3080" -> 30, "RTX 5070 Ti" -> 50; workstation "RTX A4000" / "RTX 4000 Ada" have no
        // consumer series, and are not counted.
        if digits.len() == 4 { digits[..2].parse().ok() } else { None }
    }

    pub fn dlss(&self) -> bool {
        self.rtx().is_some()
    }

    /// DLSS frame generation runs on RTX 40 and later.
    pub fn dlss_framegen(&self) -> bool {
        self.rtx().is_some_and(|s| s >= 40)
    }

    pub fn summary(&self) -> String {
        let gb = |mb: u64| if mb == 0 { "?".to_owned() } else { format!("{:.0} GB", mb as f64 / 1024.0) };
        format!("{}  ·  {} video memory  ·  {} RAM  ·  {} threads", self.gpu, gb(self.vram_mb), gb(self.ram_mb), self.threads)
    }
}

fn vendor_of(id: u32) -> Vendor {
    match id {
        0x10DE => Vendor::Nvidia,
        0x1002 | 0x1022 => Vendor::Amd,
        0x8086 => Vendor::Intel,
        _ => Vendor::Other,
    }
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(0, |n| n.get())
}

#[cfg(windows)]
pub fn detect() -> Hardware {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut best: Option<(String, Vendor, u64)> = None;
    // SAFETY: plain DXGI calls on objects this function owns.
    unsafe {
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut i = 0;
            while let Ok(adapter) = factory.EnumAdapters1(i) {
                i += 1;
                let Ok(desc) = adapter.GetDesc1() else { continue };
                if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                let len = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
                let name = String::from_utf16_lossy(&desc.Description[..len]).trim().to_owned();
                let vram = desc.DedicatedVideoMemory as u64 >> 20;
                if best.as_ref().is_none_or(|b| vram > b.2) {
                    best = Some((name, vendor_of(desc.VendorId), vram));
                }
            }
        }
    }
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: a sized structure of ours.
    let ram_mb = if unsafe { GlobalMemoryStatusEx(&mut status) }.is_ok() { status.ullTotalPhys >> 20 } else { 0 };
    let (gpu, vendor, vram_mb) = best.unwrap_or_else(|| ("No graphics card found".to_owned(), Vendor::Other, 0));
    Hardware { gpu, vendor, vram_mb, ram_mb, threads: threads() }
}

#[cfg(not(windows))]
pub fn detect() -> Hardware {
    let ram_mb = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|m| m.lines().find(|l| l.starts_with("MemTotal:"))?.split_whitespace().nth(1)?.parse::<u64>().ok())
        .map_or(0, |kb| kb >> 10);
    let _ = vendor_of;
    Hardware { gpu: "(graphics card detected on Windows)".to_owned(), vendor: Vendor::Other, vram_mb: 0, ram_mb, threads: threads() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, vendor: Vendor) -> Hardware {
        Hardware { gpu: name.into(), vendor, vram_mb: 10240, ram_mb: 32768, threads: 16 }
    }

    #[test]
    fn rtx_series_from_names() {
        assert_eq!(card("NVIDIA GeForce RTX 3080", Vendor::Nvidia).rtx(), Some(30));
        assert_eq!(card("NVIDIA GeForce RTX 5070 Ti", Vendor::Nvidia).rtx(), Some(50));
        assert_eq!(card("NVIDIA GeForce RTX 2060 SUPER", Vendor::Nvidia).rtx(), Some(20));
        assert_eq!(card("NVIDIA RTX A4000", Vendor::Nvidia).rtx(), None);
        assert_eq!(card("NVIDIA GeForce GTX 1080 Ti", Vendor::Nvidia).rtx(), None);
        assert_eq!(card("AMD Radeon RX 7900 XTX", Vendor::Amd).rtx(), None);
        assert!(!card("NVIDIA GeForce RTX 3080", Vendor::Nvidia).dlss_framegen());
        assert!(card("NVIDIA GeForce RTX 4070", Vendor::Nvidia).dlss_framegen());
    }
}
