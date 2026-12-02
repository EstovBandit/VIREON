//! Samplers as the host describes them, from the console's sampler
//! description (`CreateSamplerX`), which names the hardware's sampler
//! fields. (Immediate samplers in shader code come decoded with the
//! translation.)

use windows::Win32::Graphics::Direct3D12::*;

/// The fields both forms share.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fields {
    /// Point 0, bilinear 1, anisotropic point 2, anisotropic bilinear 3.
    mag: u32,
    min: u32,
    /// None 0, point 1, linear 2.
    mip: u32,
    /// Plain 0, minimum 1, maximum 2.
    mode: u32,
    /// Host address modes.
    address: [u32; 3],
    anisotropy: u32,
    /// Host comparison function.
    compare: u32,
    min_lod: f32,
    max_lod: f32,
    bias: f32,
    border: [f32; 4],
}

/// Which host sampler a console sampler becomes (VIREON).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Variant {
    /// As before: a comparison sampler when its function is a real test
    /// (less ... greater-or-equal), else a plain one.
    Inferred,
    /// For instructions that do not compare (min/max reduction kept).
    Plain,
    /// For the comparison instructions (`_c`): a comparison sampler with
    /// the sampler's function, never and always included.
    Comparison,
}

/// `VICTORY_SAMPLER_VARIANTS=1` (VIREON; off by default until a run shows
/// the title's sampler heaps fit): every heap sampler is written twice, a
/// plain one at its slot and a comparison one [`VARIANT_OFFSET`] slots on,
/// and the translator (`victory_shader::emit`, the same switch) reads the
/// one its instruction needs. The console compares when the instruction
/// says so, with the sampler's function; the host's sampler kind had to be
/// guessed from that function, so a comparison with a sampler of function
/// always or never read a plain sampler, and a plain read of a sampler with
/// a real test read a comparison one (both undefined on the host). Only for
/// title sampler heaps of at most [`VARIANT_OFFSET`] samplers: the host's
/// shader-visible sampler heaps hold 2,048.
pub(crate) fn variants() -> bool {
    victory_shader::emit::sampler_variants()
}

/// Where a sampler's comparison variant lies past its own slot.
pub(crate) const VARIANT_OFFSET: u32 = victory_shader::emit::SAMPLER_VARIANT_OFFSET;

/// The variant `v` of a sampler the title described for the host
/// (`CreateSampler`, a D3D12 description): its comparison bit set or
/// cleared, its function kept (a comparison sampler with function 0, none,
/// takes never).
pub(crate) fn variant_of(desc: &D3D12_SAMPLER_DESC, v: Variant) -> D3D12_SAMPLER_DESC {
    let filter = desc.Filter.0 as u32;
    let reduction = filter >> 7 & 3;
    let reduction = match v {
        Variant::Inferred => reduction,
        Variant::Plain if reduction == 1 => 0,
        Variant::Plain => reduction,
        Variant::Comparison => 1,
    };
    let func = if v == Variant::Comparison && desc.ComparisonFunc.0 == 0 { D3D12_COMPARISON_FUNC_NEVER } else { desc.ComparisonFunc };
    D3D12_SAMPLER_DESC { Filter: D3D12_FILTER((filter & !(3 << 7) | reduction << 7) as i32), ComparisonFunc: func, ..*desc }
}

impl Fields {
    /// `aniso_point_mip`: the host filters anisotropically with point mips
    /// ([`aniso_point_mip`]).
    fn host(&self, aniso_point_mip: bool) -> D3D12_SAMPLER_DESC {
        self.host_as(aniso_point_mip, Variant::Inferred)
    }

    fn host_as(&self, aniso_point_mip: bool, variant: Variant) -> D3D12_SAMPLER_DESC {
        let linear = |f: u32| u32::from(f == 1 || f == 3);
        let aniso = self.mag >= 2 || self.min >= 2;
        // The console compares when the instruction says so, with the
        // sampler's function; the host needs a comparison sampler for that.
        // A sampler given a real test (less ... greater-or-equal) is one;
        // never, always and none are plain samplers.
        const LESS: u32 = 2;
        const GREATER_EQUAL: u32 = 7;
        let compares = match variant {
            Variant::Inferred => (LESS..=GREATER_EQUAL).contains(&self.compare),
            Variant::Plain => false,
            Variant::Comparison => true,
        };
        let reduction = match (variant, self.mode) {
            // A comparison instruction compares, whatever the reduction.
            (Variant::Comparison, _) => 1,
            (_, 1) => 2,
            (_, 2) => 3,
            _ => u32::from(compares),
        };
        let filter = if aniso {
            // Anisotropic with point mips where the host has it, as for
            // static samplers (`victory_shader::emit::StaticSampler`);
            // else with linear mips, the nearest.
            0x54 | u32::from(self.mip == 2 || !aniso_point_mip)
        } else {
            linear(self.min) << 4 | linear(self.mag) << 2 | u32::from(self.mip == 2)
        };
        let min_lod = finite_lod(self.min_lod, 0.0);
        // Without a mip filter the console clamps sampling to `min_lod`.
        let max_lod = if self.mip == 0 {
            min_lod
        } else {
            finite_lod(self.max_lod, min_lod).max(min_lod)
        };
        D3D12_SAMPLER_DESC {
            Filter: D3D12_FILTER((reduction << 7 | filter) as i32),
            AddressU: address_mode(self.address[0]),
            AddressV: address_mode(self.address[1]),
            AddressW: address_mode(self.address[2]),
            MipLODBias: if self.bias.is_nan() {
                0.0
            } else {
                self.bias
                    .clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX)
            },
            MaxAnisotropy: if aniso {
                self.anisotropy.clamp(1, 16)
            } else {
                1
            },
            ComparisonFunc: if reduction == 1 {
                // (0, none, is never: what a comparison with no function set gives.)
                D3D12_COMPARISON_FUNC(self.compare.max(1) as i32)
            } else {
                D3D12_COMPARISON_FUNC_NEVER
            },
            BorderColor: self.border,
            MinLOD: min_lod,
            MaxLOD: max_lod,
        }
    }
}

struct HeldDevice(#[allow(dead_code)] ID3D12Device);

// SAFETY: `ID3D12Device` is a free-threaded COM object; held only to keep its
// reference count positive so its raw pointer cannot be reused by a new device.
unsafe impl Send for HeldDevice {}
// SAFETY: as above.
unsafe impl Sync for HeldDevice {}

fn query_aniso_point_mip(device: &ID3D12Device) -> bool {
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS19::default();
    // SAFETY: the feature query writes the structure of the given size.
    // Older runtimes may not recognize OPTIONS19; that means no support.
    unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS19,
            (&raw mut options).cast(),
            size_of_val(&options) as u32,
        )
    }
    .is_ok()
        && options.AnisoFilterWithPointMipSupported.as_bool()
}

/// Whether `device` filters anisotropically with point mips
/// (`D3D12_OPTIONS19`, optional): cached per `ID3D12Device` while retaining a
/// COM reference so raw device pointers cannot suffer ABA reuse across
/// temporary test devices. Older runtimes do not know the query, which means no.
pub(crate) fn aniso_point_mip(device: &ID3D12Device) -> bool {
    use std::sync::{OnceLock, RwLock};
    use windows::core::Interface;
    static FIRST: OnceLock<(usize, HeldDevice, bool)> = OnceLock::new();
    let raw = device.as_raw() as usize;
    let &(first_raw, _, first_val) = FIRST.get_or_init(|| {
        (raw, HeldDevice(device.clone()), query_aniso_point_mip(device))
    });
    if first_raw == raw {
        return first_val;
    }
    static OTHERS: RwLock<Vec<(usize, HeldDevice, bool)>> = RwLock::new(Vec::new());
    if let Some(&(_, _, val)) = OTHERS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|&&(d, _, _)| d == raw)
    {
        return val;
    }
    let val = query_aniso_point_mip(device);
    let mut others = OTHERS.write().unwrap_or_else(|e| e.into_inner());
    if let Some(&(_, _, existing)) = others.iter().find(|&&(d, _, _)| d == raw) {
        return existing;
    }
    others.push((raw, HeldDevice(device.clone()), val));
    val
}

/// Maps a console address mode (`1..=5`) to host D3D12, falling back to `CLAMP`.
fn address_mode(mode: u32) -> D3D12_TEXTURE_ADDRESS_MODE {
    match mode {
        1..=5 => D3D12_TEXTURE_ADDRESS_MODE(mode as i32),
        _ => D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
    }
}

/// Sanitizes an LOD bound for D3D12, substituting `fallback` for `NaN` and clamping infinities.
fn finite_lod(value: f32, fallback: f32) -> f32 {
    if value.is_nan() {
        fallback
    } else {
        value.clamp(-D3D12_FLOAT32_MAX, D3D12_FLOAT32_MAX)
    }
}

/// The console's sampler description (27 words): flags, magnification,
/// minification, mip and depth filters, filter mode, three address modes,
/// minimum and maximum LOD, LOD bias, secondary bias, anisotropy, its bias
/// and threshold, comparison, border color, then tuning words.
/// `aniso_point_mip`: as [`aniso_point_mip`] says.
pub(crate) fn console(words: &[u32; 27], aniso_point_mip: bool) -> D3D12_SAMPLER_DESC {
    fields(words).host(aniso_point_mip)
}

/// [`console`] as variant `variant` ([`variants`]).
pub(crate) fn console_as(words: &[u32; 27], aniso_point_mip: bool, variant: Variant) -> D3D12_SAMPLER_DESC {
    fields(words).host_as(aniso_point_mip, variant)
}

fn fields(words: &[u32; 27]) -> Fields {
    let f = |i: usize| f32::from_bits(words[i]);
    Fields {
        mag: words[1],
        min: words[2],
        mip: words[3],
        mode: words[5],
        address: [words[6], words[7], words[8]],
        min_lod: f(9),
        max_lod: f(10),
        bias: f(11),
        anisotropy: words[13],
        compare: words[16],
        border: [f(17), f(18), f(19), f(20)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// VIREON: the plain and the comparison variant of one descriptor, for every function:
    /// less and greater-or-equal, and never and always, which the inferred kind made plain
    /// (a comparison read of them was undefined on the host).
    #[test]
    fn plain_and_comparison_variants_of_one_descriptor() {
        let mut w = [0u32; 27];
        w[1] = 1;
        w[2] = 1;
        w[3] = 2;
        w[10] = 13.0f32.to_bits();
        for (func, inferred_compares) in [(2, true), (7, true), (1, false), (8, false), (4, true), (0, false)] {
            w[16] = func;
            let plain = console_as(&w, true, Variant::Plain);
            let cmp = console_as(&w, true, Variant::Comparison);
            let inferred = console(&w, true);
            assert_eq!(plain.Filter.0 >> 7 & 3, 0, "func {func}: plain");
            assert_eq!(cmp.Filter.0 >> 7 & 3, 1, "func {func}: comparison");
            assert_eq!(cmp.ComparisonFunc.0, func.max(1) as i32, "func {func}: its own function, never for none");
            assert_eq!(inferred.Filter.0 >> 7 & 3 == 1, inferred_compares, "func {func}: as before");
            // The filtering is the same in both.
            assert_eq!(plain.Filter.0 & 0x7F, cmp.Filter.0 & 0x7F);
        }
        // A minimum reduction stays in the plain one; the comparison one compares.
        w[5] = 1;
        w[16] = 4;
        assert_eq!(console_as(&w, true, Variant::Plain).Filter.0 >> 7 & 3, 2);
        assert_eq!(console_as(&w, true, Variant::Comparison).Filter.0 >> 7 & 3, 1);
        // A D3D12 description: the comparison bit set or cleared, the function kept.
        let d3d = D3D12_SAMPLER_DESC {
            Filter: D3D12_FILTER_COMPARISON_MIN_MAG_LINEAR_MIP_POINT,
            ComparisonFunc: D3D12_COMPARISON_FUNC_ALWAYS,
            ..Default::default()
        };
        assert_eq!(variant_of(&d3d, Variant::Plain).Filter, D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT);
        assert_eq!(variant_of(&d3d, Variant::Comparison).Filter, d3d.Filter);
        let plain = D3D12_SAMPLER_DESC { Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR, ..Default::default() };
        let c = variant_of(&plain, Variant::Comparison);
        assert_eq!((c.Filter, c.ComparisonFunc), (D3D12_FILTER_COMPARISON_MIN_MAG_MIP_LINEAR, D3D12_COMPARISON_FUNC_NEVER));
    }

    #[test]
    fn console_descriptions_decode() {
        let mut w = [0u32; 27];
        w[1] = 1; // bilinear magnification
        w[2] = 0; // point minification
        w[3] = 2; // linear mips
        w[6..9].copy_from_slice(&[3, 3, 3]);
        w[10] = 1000.0f32.to_bits();
        let d = console(&w, true);
        assert_eq!(d.Filter.0, 0x5, "min point, mag and mip linear");
        assert_eq!(d.AddressW, D3D12_TEXTURE_ADDRESS_MODE_CLAMP);
        assert_eq!(d.MaxLOD, 1000.0);
        // A less-or-equal test makes a comparison sampler; never does not.
        w[16] = 4;
        assert_eq!(console(&w, true).Filter.0, 0x85);
        assert_eq!(
            console(&w, true).ComparisonFunc,
            D3D12_COMPARISON_FUNC_LESS_EQUAL
        );
        w[16] = 1;
        assert_eq!(console(&w, true).Filter.0, 0x5);
    }

    /// Anisotropic samplers keep their mip filter: point mips where the
    /// host has anisotropic point-mip filtering (as static samplers do),
    /// linear mips where it has not; comparison and min/max reduction
    /// stay.
    #[test]
    fn anisotropic_samplers_keep_point_mips_where_the_host_can() {
        let mut w = [0u32; 27];
        w[1] = 3; // anisotropic bilinear magnification
        w[2] = 3; // and minification
        w[13] = 8;
        for (mip, supported, filter) in [
            (1, true, 0x54),
            (1, false, 0x55),
            (2, true, 0x55),
            (2, false, 0x55),
            (0, true, 0x54),
        ] {
            w[3] = mip;
            let d = console(&w, supported);
            assert_eq!(
                d.Filter.0, filter,
                "mip filter {mip}, point-mip support {supported}"
            );
            assert_eq!(d.MaxAnisotropy, 8);
        }
        w[3] = 1;
        w[16] = 4; // less or equal: a comparison sampler
        assert_eq!(console(&w, true).Filter.0, 0xd4);
        assert_eq!(console(&w, false).Filter.0, 0xd5);
        w[16] = 0;
        w[5] = 2; // maximum reduction
        assert_eq!(console(&w, true).Filter.0, 0x1d4);
        assert_eq!(console(&w, false).Filter.0, 0x1d5);
        w[5] = 1; // minimum reduction
        assert_eq!(console(&w, true).Filter.0, 0x154);
        assert_eq!(console(&w, false).Filter.0, 0x155);
    }

    /// The host takes the anisotropic samplers it says it can filter: a
    /// point-mip one where it has the feature, made in a sampler heap of
    /// ours, leaves the device as it was. It says which it made (a run
    /// without a device says it was skipped).
    #[test]
    fn the_host_takes_its_anisotropic_samplers() {
        let Some(host) = crate::host::host() else {
            eprintln!("skipped: no host GPU here");
            return;
        };
        let supported = aniso_point_mip(&host.device);
        let mut w = [0u32; 27];
        (w[1], w[2], w[3], w[13]) = (3, 3, 1, 16);
        let desc = console(&w, supported);
        assert_eq!(desc.Filter.0, if supported { 0x54 } else { 0x55 });
        let heap_desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER,
            NumDescriptors: 1,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
            NodeMask: 0,
        };
        // SAFETY: plain creation; the slot is the heap's first.
        unsafe {
            let heap: ID3D12DescriptorHeap = host.device.CreateDescriptorHeap(&heap_desc).unwrap();
            host.device
                .CreateSampler(&desc, heap.GetCPUDescriptorHandleForHeapStart());
            assert!(
                host.device.GetDeviceRemovedReason().is_ok(),
                "point-mip support {supported}"
            );
        }
        eprintln!("made an anisotropic sampler, filter {:#x}", desc.Filter.0);
    }

    #[test]
    fn mip_none_clamps_to_min_lod_and_inverted_lod_range_clamps() {
        let mut w = [0u32; 27];
        w[3] = 0; // mip none
        w[9] = 3.0f32.to_bits();
        w[10] = 8.0f32.to_bits();
        let d = console(&w, true);
        assert_eq!((d.MinLOD, d.MaxLOD), (3.0, 3.0));

        w[9] = f32::NAN.to_bits();
        w[10] = 8.0f32.to_bits();
        let d = console(&w, true);
        assert_eq!((d.MinLOD, d.MaxLOD), (0.0, 0.0));

        w[9] = f32::INFINITY.to_bits();
        w[10] = 8.0f32.to_bits();
        let d = console(&w, true);
        assert_eq!((d.MinLOD, d.MaxLOD), (D3D12_FLOAT32_MAX, D3D12_FLOAT32_MAX));

        w[3] = 2; // linear mips
        w[9] = 4.0f32.to_bits();
        w[10] = 1.0f32.to_bits();
        let d = console(&w, true);
        assert_eq!((d.MinLOD, d.MaxLOD), (4.0, 4.0));

        w[9] = f32::NAN.to_bits();
        w[10] = f32::INFINITY.to_bits();
        let d = console(&w, true);
        assert_eq!((d.MinLOD, d.MaxLOD), (0.0, D3D12_FLOAT32_MAX));

        w[9] = 2.5f32.to_bits();
        w[10] = f32::NAN.to_bits();
        let d = console(&w, true);
        assert_eq!((d.MinLOD, d.MaxLOD), (2.5, 2.5));

        w[9] = f32::NEG_INFINITY.to_bits();
        w[10] = f32::NEG_INFINITY.to_bits();
        let d = console(&w, true);
        assert_eq!(
            (d.MinLOD, d.MaxLOD),
            (-D3D12_FLOAT32_MAX, -D3D12_FLOAT32_MAX)
        );
    }

    #[test]
    fn bias_address_and_comparison_stay_in_host_bounds() {
        let mut w = [0u32; 27];
        w[6..9].copy_from_slice(&[0, 6, 3]);
        w[11] = 24.0f32.to_bits();
        w[16] = 99;
        let d = console(&w, true);
        assert_eq!(d.MipLODBias, D3D12_MIP_LOD_BIAS_MAX);
        assert_eq!(
            [d.AddressU, d.AddressV, d.AddressW],
            [D3D12_TEXTURE_ADDRESS_MODE_CLAMP; 3]
        );
        assert_eq!(d.ComparisonFunc, D3D12_COMPARISON_FUNC_NEVER);

        w[11] = (-24.0f32).to_bits();
        w[5] = 1; // minimum reduction
        w[16] = 4; // less-or-equal, ignored when reduction != 1
        let d = console(&w, true);
        assert_eq!(d.MipLODBias, D3D12_MIP_LOD_BIAS_MIN);
        assert_eq!(d.ComparisonFunc, D3D12_COMPARISON_FUNC_NEVER);

        w[11] = f32::NAN.to_bits();
        w[5] = 0; // plain mode, reduction == 1 from compare == 4
        w[6..9].copy_from_slice(&[1, 4, 5]);
        w[16] = 4;
        let d = console(&w, true);
        assert_eq!(d.MipLODBias, 0.0);
        assert_eq!(
            [d.AddressU, d.AddressV, d.AddressW],
            [
                D3D12_TEXTURE_ADDRESS_MODE_WRAP,
                D3D12_TEXTURE_ADDRESS_MODE_BORDER,
                D3D12_TEXTURE_ADDRESS_MODE_MIRROR_ONCE,
            ]
        );
        assert_eq!(d.ComparisonFunc, D3D12_COMPARISON_FUNC_LESS_EQUAL);
    }
}
