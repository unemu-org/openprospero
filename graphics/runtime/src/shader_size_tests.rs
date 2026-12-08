// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Module size of sampling-heavy authored shaders (S35 LN15: a pixel shader with
//! software-sampled mip chains became a 3 MB module that took 125 s to compile).
use super::*;

fn rgba16f(tile: u32, last: u32) -> Vec<u32> {
    // 16_16_16_16 FLOAT, 960x540, 2D, pitch 960.
    vec![
        0x10000 >> 8,
        12 << 20 | 7 << 26,
        959 | 539 << 14,
        4 | 5 << 3 | 6 << 6 | 7 << 9 | last << 16 | tile << 20 | 9 << 28,
        959 << 13,
        0,
        0,
        0,
    ]
}

fn linear_clamp() -> Sampler {
    Sampler::new([2 | 2 << 3, 15 * 256 << 12, 1 << 20 | 1 << 22 | 2 << 26, 0]).unwrap()
}

fn op(name: &str) -> u32 {
    opcodes::MIMG.iter().find(|(_, n)| *n == name).unwrap().0 as u32
}

fn sample_code(name: &str, count: usize) -> (Vec<u32>, Vec<usize>) {
    let mut code = initial();
    let mut sites = Vec::new();
    for _ in 0..count {
        // LOD math: v2 = max(0, (v0 + v2) * v1), then the sample.
        code.extend([0x0604_0500, 0x1004_0501, 0x2004_0480]);
        sites.push(code.len());
        code.extend([0xf000_0000 | op(name) << 18 | 15 << 8, 4 << 8 | 2 << 21]);
        code.extend(alu(1));
    }
    (finish(code), sites)
}

fn measure(
    name: &str,
    tile: u32,
    last: u32,
    route: Option<opgpu_gcn_spirv::image::SampleType>,
    count: usize,
    fast: bool,
) -> usize {
    let (code, sites) = sample_code(name, count);
    let b = Bindings {
        resources: vec![Resource::new(&rgba16f(tile, last)).unwrap()],
        samplers: vec![linear_clamp()],
    };
    let mut a = abi().with_images(sites.iter().map(|&s| (s, b.clone())).collect());
    if let Some(kind) = route {
        a = a.with_native_images(sites.iter().map(|&s| ((s, 0, 0), (0, kind))).collect());
    }
    let p = Program::build(&code, Kind::Shader).unwrap();
    let opts = Options {
        float_mode: if fast {
            opgpu_gcn_spirv::FloatMode::Fast
        } else {
            opgpu_gcn_spirv::FloatMode::Exact
        },
        ..Options::default()
    };
    let c = compile_full_shape(&p, &BTreeMap::new(), &mut a, &opts).unwrap();
    spirv_val(&c.words);
    if std::env::var_os("OPGPU_SIZE_DIR").is_some() {
        let bytes: Vec<_> = c.words.iter().flat_map(|w| w.to_le_bytes()).collect();
        std::fs::write(
            format!(
                "{}/size-{name}-{tile}-{last}-{route:?}-{count}-{fast}.spv",
                std::env::var("OPGPU_SIZE_DIR").unwrap()
            ),
            bytes,
        )
        .unwrap();
    }
    c.words.len()
}

fn spirv_val(words: &[u32]) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "opgpu-size-{}-{}.spv",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let bytes: Vec<_> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    std::fs::write(&path, bytes).unwrap();
    let tool = std::env::var("SPIRV_VAL").unwrap_or_else(|_| "spirv-val".into());
    let result = std::process::Command::new(&tool)
        .args(["--target-env", "vulkan1.1"])
        .arg(&path)
        .output();
    std::fs::remove_file(&path).unwrap();
    let result = result.unwrap_or_else(|e| {
        panic!("{tool} cannot run ({e}); install SPIRV-Tools or set SPIRV_VAL")
    });
    assert!(
        result.status.success(),
        "sampling module validation: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}

/// 64 image_sample_l sites with LOD math, each over a full RGBA16F mip chain
/// (960x540, ten levels, 2D tiled, trilinear): module size must grow linearly
/// in the number of sites with a small constant, independent of the level count.
/// Before the S35 LN15 fix this module was 15.0 MB (234 KB per site).
#[test]
fn sampling_heavy_module_size_is_linear_and_bounded() {
    use opgpu_gcn_spirv::image::SampleType as T;
    const SITES: usize = 64;
    for fast in [false, true] {
        let bytes =
            |last, route, count| 4 * measure("image_sample_l", 13, last, route, count, fast);
        let (one, many) = (bytes(9, None, 1), bytes(9, None, SITES));
        let per_site = (many - one) / (SITES - 1);
        eprintln!("software fast={fast}: one={one} sixty_four={many} per_site={per_site}");
        assert!(per_site <= 24 << 10, "software bytes per site {per_site}");
        assert!(many <= 2 << 20, "software module bytes {many}");
        // Two levels cost the same as ten: levels are data, not code.
        let two = (bytes(1, None, SITES) - bytes(1, None, 1)) / (SITES - 1);
        assert!(
            per_site * 10 <= two * 11,
            "ten levels {per_site} vs two {two}"
        );
        for route in [T::FloatBounded, T::NativeFloat] {
            let (one, many) = (bytes(9, Some(route), 1), bytes(9, Some(route), SITES));
            let per_site = (many - one) / (SITES - 1);
            eprintln!("{route:?} fast={fast}: one={one} sixty_four={many} per_site={per_site}");
            assert!(per_site <= 8 << 10, "{route:?} bytes per site {per_site}");
        }
    }
}

#[test]
#[ignore]
fn size_per_instruction_class() {
    use opgpu_gcn_spirv::image::SampleType as T;
    for route in [None, Some(T::FloatBounded), Some(T::NativeFloat)] {
        for name in ["image_sample", "image_sample_l", "image_sample_lz"] {
            for (tile, last) in [(8, 0), (13, 0), (13, 3), (13, 9)] {
                let Ok(one) =
                    std::panic::catch_unwind(|| measure(name, tile, last, route, 1, true))
                else {
                    eprintln!("size route={route:?} {name} tile={tile} last={last}: refused");
                    continue;
                };
                let many = measure(name, tile, last, route, 64, true);
                eprintln!(
                    "size route={route:?} {name} tile={tile} last={last}: one_bytes={} sixty_four_bytes={} bytes_per_site={}",
                    one * 4, many * 4, (many - one) * 4 / 63
                );
            }
        }
    }
}
