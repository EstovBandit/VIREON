//! Comparison reads of a depth map, on WARP and the host GPU (VIREON): `image_sample_c_lz`,
//! `image_sample_c_lz_o` and `image_gather4_c` through one heap sampler whose plain and
//! comparison variants the instruction picks (`sampler_variants`), with the functions less,
//! greater-or-equal, always and never, an offset, a filtered edge, and a plain read of the same
//! descriptor (what an alpha test's read is).

use super::host::{Dispatch, Host, Root, View};
use super::intersect_tests::build_compute_shader;
use crate::native::{
    ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource,
};
use windows::Win32::Graphics::Direct3D12::*;

/// A 4x4 depth map: texel (x, y) holds (x + 4y) / 16.
fn depth() -> Vec<f32> {
    (0..16).map(|i| i as f32 / 16.0).collect()
}

/// The centre of texel `i` along an axis of four.
fn centre(i: f32) -> f32 {
    (i + 0.5) / 4.0
}

/// MIMG, 2D, dmask R, address from v0, SRV s16, sampler s24, result v10.
fn mimg(op: u32) -> [u32; 2] {
    [0xF000_0108 | (op << 18), 0x00C4_0A00]
}

/// The program, and the dwords each case stores.
fn program() -> (NativeProgram, usize) {
    let mut words = vec![
        0xBE81_0380,
        0xBE83_0380, // s1, s3 = 0 (upper halves of the tables)
        0xF40C_0400,
        0xFA00_0000, // the depth map's SRV to s[16:23] from s[0:1]
        0xF408_0300,
        0xFA00_0020, // the raw output UAV to s[12:15] from s[0:1]+32
        0xF408_0601,
        0xFA00_0000, // the heap sampler to s[24:27] from s[2:3]
        0x7E1E_0280, // v15 = 0 for output byte offsets
    ];
    let mut out = 0u32;
    let mut case = |words: &mut Vec<u32>, op: u32, addr: &[u32], channels: u32| {
        for (reg, value) in addr.iter().enumerate() {
            words.extend([0x7E00_02FF | ((reg as u32) << 17), *value]);
        }
        words.extend(mimg(op));
        for ch in 0..channels {
            // buffer_store_dword v10+ch, v15, s[12:15], 0 offen offset
            words.extend([0xE070_1000 | (out * 4), 0x8003_000F | ((10 + ch) << 8)]);
            out += 1;
        }
    };
    let f = |x: f32| x.to_bits();
    // A: a plain read of the same descriptor at texel (1, 1).
    case(&mut words, 0x27, &[f(centre(1.0)), f(centre(1.0))], 1);
    // B: image_sample_c_lz at texel (1, 1), reference 0.35.
    case(&mut words, 0x2f, &[f(0.35), f(centre(1.0)), f(centre(1.0))], 1);
    // C: image_sample_c_lz_o, offset (+1, 0): texel (2, 1), reference 0.35.
    case(&mut words, 0x3f, &[1, f(0.35), f(centre(1.0)), f(centre(1.0))], 1);
    // D: the filtered edge: a quarter of the way from texel (1, 1) to (2, 1), reference 0.35.
    case(&mut words, 0x2f, &[f(0.35), f(centre(1.25)), f(centre(1.0))], 1);
    // E: image_gather4_c where texels (1..2, 1..2) meet, reference 0.45: four results.
    // (A gather's dmask picks the channel; its result is four values in v10-v13.)
    for (reg, value) in [f(0.45), f(0.5), f(0.5)].iter().enumerate() {
        words.extend([0x7E00_02FF | ((reg as u32) << 17), *value]);
    }
    words.extend(mimg(0x48));
    for ch in 0..4 {
        words.extend([0xE070_1000 | (out * 4), 0x8003_000F | ((10 + ch) << 8)]);
        out += 1;
    }
    words.push(0xBF81_0000); // s_endpgm
    let table = |slot, user_data| RootParam { root: RootType::Table, table_offset_dwords: 0, sgprs: 1, base_register: 0, user_data, slot };
    let range = |kind, at, words, slot, user_data| UsedResource { kind, root: RootType::Table, table_offset_dwords: at, lower_bound: 0, stride: 0, dwords: words, user_data, slot };
    let native = NativeProgram {
        stage: HwStage::Cs,
        wave64: false,
        vgprs: 16,
        layout: vec![table(0, 0), table(1, 2)],
        used: vec![range(ResourceType::Srv, 0, 8, 0, 0), range(ResourceType::Uav, 8, 4, 0, 0), range(ResourceType::Sampler, 0, 4, 1, 2)],
        io: StageIo::Cs(ComputeIo { rsrc2: 3 << 1, threads: [1, 1, 1] }),
        code: words.into_iter().flat_map(u32::to_le_bytes).collect(),
    };
    (native, out as usize)
}

#[test]
fn comparison_reads_take_the_comparison_variant_with_every_function() {
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    super::shader::SAMPLER_VARIANTS_HERE.set(Some(true));
    let (native, n) = program();
    let translated = build_compute_shader(&native);
    super::shader::SAMPLER_VARIANTS_HERE.set(None);
    let shader = translated.expect("comparison reads translate").0;
    let plain = D3D12_SAMPLER_DESC {
        Filter: D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT,
        AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        MaxAnisotropy: 1,
        ..Default::default()
    };
    // (func, B, C, D, E): texel (1, 1) is 0.3125, (2, 1) 0.375, the gather's four 0.5625,
    // 0.625, 0.375, 0.3125; a comparison passes where `reference FUNC texel`.
    let cases = [
        (D3D12_COMPARISON_FUNC_LESS, 0.0, 1.0, 0.25, [1.0, 1.0, 0.0, 0.0]),
        (D3D12_COMPARISON_FUNC_GREATER_EQUAL, 1.0, 0.0, 0.75, [0.0, 0.0, 1.0, 1.0]),
        (D3D12_COMPARISON_FUNC_ALWAYS, 1.0, 1.0, 1.0, [1.0; 4]),
        (D3D12_COMPARISON_FUNC_NEVER, 0.0, 0.0, 0.0, [0.0; 4]),
    ];
    let texels = depth();
    for (name, warp) in [("WARP", true), ("hardware", false)] {
        let Ok(host) = Host::new(warp) else {
            eprintln!("no SM 6.6 {name} device; skipped");
            continue;
        };
        let (root, pso) = host.compute_pipeline(&shader).unwrap();
        for (func, b, c, d, e) in cases {
            // The plain sampler at its slot, its comparison variant 1,024 on.
            let mut samplers = vec![plain; 1025];
            samplers[1024] = D3D12_SAMPLER_DESC { Filter: D3D12_FILTER_COMPARISON_MIN_MAG_LINEAR_MIP_POINT, ComparisonFunc: func, ..plain };
            let out = host
                .dispatch(&root, &pso, &Dispatch {
                    roots: vec![(0, Root::Constants(vec![0; shader.user_data_dwords() as usize]))],
                    views: &[View::Depth(4, 4, &texels), View::RawUav(n as u32)],
                    samplers: &samplers,
                    groups: [1, 1, 1],
                })
                .unwrap();
            let got: Vec<f32> = out[0].iter().copied().map(f32::from_bits).collect();
            let want = [0.3125, b, c, d, e[0], e[1], e[2], e[3]];
            for (k, (g, w)) in got.iter().zip(want).enumerate() {
                assert!((g - w).abs() < 1.0 / 64.0, "{name}, function {}: result {k} is {g}, wants {w} (all: {got:?})", func.0);
            }
            eprintln!("{name}, function {}: {got:?}", func.0);
        }
    }
}

/// Without the variants, a comparison read keeps the sampler's own slot (as before); with them
/// the index differs: the switch changes the translation, so it is part of the cache key.
#[test]
fn the_variants_switch_changes_the_translation() {
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (native, _) = program();
    let off = build_compute_shader(&native).expect("translates").0;
    super::shader::SAMPLER_VARIANTS_HERE.set(Some(true));
    let on = build_compute_shader(&native);
    super::shader::SAMPLER_VARIANTS_HERE.set(None);
    let on = on.expect("translates").0;
    assert_ne!(off.dxil, on.dxil);
    assert!(super::SWITCHES.split(',').any(|s| s == "VICTORY_SAMPLER_VARIANTS"), "the fingerprint reads the switch");
    assert!(super::translation_fingerprint().starts_with(env!("VICTORY_SHADER_SOURCE_HASH").as_bytes()), "a new translator is a new key: old refusals are asked again");
}
