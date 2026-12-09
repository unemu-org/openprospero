// SPDX-License-Identifier: BSD-2-Clause
use super::*;
use std::sync::{
    atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst},
    Mutex,
};

#[derive(Default)]
struct Driver {
    calls: Mutex<Vec<CompileKey>>,
    next: AtomicU64,
    destroyed: AtomicUsize,
    overlap: Option<(Mutex<usize>, std::sync::Condvar, usize)>,
    overlap_timeouts: AtomicUsize,
}
impl Driver {
    fn enter_compile(&self) {
        if let Some((arrived, ready, expected)) = &self.overlap {
            let mut arrived = arrived.lock().unwrap();
            *arrived += 1;
            ready.notify_all();
            let (_guard, timeout) = ready
                .wait_timeout_while(arrived, std::time::Duration::from_secs(2), |n| {
                    *n < *expected
                })
                .unwrap();
            if timeout.timed_out() {
                self.overlap_timeouts.fetch_add(1, SeqCst);
            }
        }
    }
}
unsafe fn driver<'a>(device: vk::Device) -> &'a Driver {
    unsafe { &*(device.as_raw() as *const Driver) }
}
unsafe extern "system" fn shader(
    _: vk::Device,
    info: *const vk::ShaderModuleCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::ShaderModule,
) -> vk::Result {
    unsafe { *out = vk::ShaderModule::from_raw(u64::from(*(*info).p_code)) };
    vk::Result::SUCCESS
}
unsafe extern "system" fn graphics(
    device: vk::Device,
    cache: vk::PipelineCache,
    count: u32,
    info: *const vk::GraphicsPipelineCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Pipeline,
) -> vk::Result {
    assert_eq!(cache.as_raw(), 77);
    assert_eq!(count, 1);
    let (d, i) = unsafe { (driver(device), &*info) };
    // Capture the key from the actual Vulkan request, independently of the
    // collected key. Any missing/static field in the recipe breaks this check.
    let mut key = unsafe {
        PipelineKey::new(
            std::slice::from_raw_parts(i.p_stages, i.stage_count as usize),
            &*i.p_vertex_input_state,
            &*i.p_input_assembly_state,
            &*i.p_viewport_state,
            &*i.p_rasterization_state,
            &*i.p_multisample_state,
            &*i.p_color_blend_state,
            &*i.p_depth_stencil_state,
            &*i.p_dynamic_state,
            vk::Format::B8G8R8A8_UNORM,
            None,
        )
    };
    key.texture_counts([0, 0]);
    d.calls.lock().unwrap().push(CompileKey::Graphics(key));
    d.enter_compile();
    let module = unsafe { (*i.p_stages).module.as_raw() };
    unsafe { *out = vk::Pipeline::from_raw(d.next.fetch_add(1, SeqCst) + 1) };
    match module {
        98 => vk::Result::ERROR_OUT_OF_DEVICE_MEMORY,
        99 => vk::Result::ERROR_INITIALIZATION_FAILED,
        _ => vk::Result::SUCCESS,
    }
}
unsafe extern "system" fn compute(
    device: vk::Device,
    cache: vk::PipelineCache,
    count: u32,
    info: *const vk::ComputePipelineCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Pipeline,
) -> vk::Result {
    assert_eq!(cache.as_raw(), 77);
    assert_eq!(count, 1);
    let (d, i) = unsafe { (driver(device), &*info) };
    d.calls
        .lock()
        .unwrap()
        .push(CompileKey::Compute(i.stage.module, i.layout));
    d.enter_compile();
    unsafe { *out = vk::Pipeline::from_raw(d.next.fetch_add(1, SeqCst) + 1) };
    vk::Result::SUCCESS
}
unsafe extern "system" fn destroy(
    device: vk::Device,
    pipeline: vk::Pipeline,
    _: *const vk::AllocationCallbacks<'_>,
) {
    if pipeline != vk::Pipeline::null() {
        unsafe { driver(device) }.destroyed.fetch_add(1, SeqCst);
    }
}
fn device(d: &Driver) -> ash::Device {
    unsafe {
        ash::Device::load_with(
            |name| match name.to_bytes() {
                b"vkCreateShaderModule" => shader as *const (),
                b"vkCreateGraphicsPipelines" => graphics as *const (),
                b"vkCreateComputePipelines" => compute as *const (),
                b"vkDestroyPipeline" => destroy as *const (),
                _ => std::ptr::null(),
            } as *const _,
            vk::Device::from_raw(d as *const _ as u64),
        )
    }
}
fn store() -> PipelineStore {
    let mut store = PipelineStore::empty_for_teardown_test();
    store.driver = vk::PipelineCache::from_raw(77);
    store
}
fn recipe(module: u64) -> GraphicsRecipe {
    GraphicsRecipe {
        modules: [vk::ShaderModule::from_raw(module); 2],
        layout: vk::PipelineLayout::from_raw(1),
        renderpass: vk::RenderPass::from_raw(1),
        colour_format: vk::Format::B8G8R8A8_UNORM,
        counts: [0; 2],
        raster_discard: false,
        cull: 0,
        clockwise: false,
        blend: Default::default(),
        dynamic_blend: false,
        stencil: Default::default(),
        depth_format: None,
        depth_test: false,
        depth_write: false,
        depth_compare: 7,
        depth_bounds: false,
        mrt: None,
    }
}
fn pending(recipe: GraphicsRecipe, fallback: Fallback) -> PipelineRef {
    let words: Arc<[u32]> = vec![recipe.modules[0].as_raw() as u32].into();
    PipelineRef::Pending(Arc::new(Request {
        key: CompileKey::Graphics(recipe.key()),
        recipe: Recipe::Graphics(recipe, [words.clone(), words]),
        fallback,
        result: OnceLock::new(),
    }))
}
fn draw_info(words: &[u32]) -> super::super::super::Draw<'_> {
    super::super::super::Draw {
        profile_key: 0,
        guest_key: 0,
        raster_discard: false,
        pipeline_fallback: None,
        vs: words,
        ps: words,
        push: &[0; 96],
        width: 1,
        height: 1,
        viewport: [0., 0., 1., 1.],
        depth: [0., 1.],
        scissor: [0, 0, 1, 1],
        cull: 0,
        clockwise: false,
        write_mask: 0,
        count: 3,
        instances: 1,
        blend: Default::default(),
        blend_constants: [0.; 4],
        depth_buffer: None,
        textures: [&[], &[]],
    }
}
#[test]
fn collected_graphics_and_compute_keys_match_recording_and_duplicates_compile_once() {
    let d = Driver::default();
    let device = device(&d);
    let mut store = store();
    let a = recipe(1);
    let mut b = recipe(2);
    b.cull = vk::CullModeFlags::BACK.as_raw();
    let module = unsafe { store.shader(&device, &[3]).unwrap() };
    let layout = vk::PipelineLayout::from_raw(1);
    let make_compute = || {
        PipelineRef::Pending(Arc::new(Request {
            key: CompileKey::Compute(module, layout),
            recipe: Recipe::Compute(module, layout, Arc::from([3])),
            fallback: None,
            result: OnceLock::new(),
        }))
    };
    let refs = [
        pending(a.clone(), None),
        make_compute(),
        pending(b.clone(), None),
        pending(a.clone(), None),
        make_compute(),
    ];
    unsafe {
        store
            .compile_pending_with_threads(&device, refs.iter(), 2)
            .unwrap()
    };
    assert_eq!(d.calls.lock().unwrap().len(), 3);
    assert_eq!(refs[0].handle(), refs[3].handle());
    assert_eq!(refs[1].handle(), refs[4].handle());
    let mut expected = HashSet::from([
        CompileKey::Graphics(a.key()),
        CompileKey::Graphics(b.key()),
        CompileKey::Compute(module, layout),
    ]);
    for key in d.calls.lock().unwrap().iter() {
        assert!(expected.remove(key));
    }
    assert!(expected.is_empty());
    let created = store.stats.pipelines_created;
    for r in [&a, &b] {
        r.with_info(|infos| unsafe {
            store
                .pipeline_with_fallback(
                    &device,
                    r.key(),
                    infos,
                    [&[r.modules[0].as_raw() as u32]; 2],
                    None,
                )
                .unwrap()
        });
    }
    unsafe {
        store
            .vertex_compute_pipeline(&device, &[3], layout, None)
            .unwrap()
    };
    // Re-record and a separate pending interval both reuse the installed maps.
    unsafe {
        store
            .compile_pending_with_threads(&device, refs.iter(), 2)
            .unwrap()
    };
    let later = [pending(a, None), pending(b, None)];
    unsafe {
        store
            .compile_pending_with_threads(&device, later.iter(), 2)
            .unwrap()
    };
    assert_eq!(store.stats.pipelines_created, created);
    assert_eq!(created, 3);
    assert_eq!(d.calls.lock().unwrap().len(), 3);
    assert_eq!(
        store.compilations.iter().map(|m| m.compile_us).sum::<u64>(),
        store.stats.compile_sum_us
    );
}
#[test]
fn one_thread_retains_first_use_creation_order() {
    let d = Driver::default();
    let device = device(&d);
    let mut store = store();
    let refs = [
        pending(recipe(3), None),
        pending(recipe(1), None),
        pending(recipe(3), None),
        pending(recipe(2), None),
    ];
    unsafe {
        store
            .compile_pending_with_threads(&device, refs.iter(), 1)
            .unwrap()
    };
    assert_eq!(
        *d.calls.lock().unwrap(),
        [3, 1, 2].map(|m| CompileKey::Graphics(recipe(m).key()))
    );
    let order = Mutex::new(Vec::new());
    assert_eq!(
        scoped_map(&[3, 1, 2], 1, |x| {
            order.lock().unwrap().push(*x);
            *x
        }),
        [3, 1, 2]
    );
    assert_eq!(*order.lock().unwrap(), [3, 1, 2]);
}
#[test]
fn worker_errors_keep_first_use_cause_and_never_recreate_during_recording_retry() {
    let d = Driver::default();
    let device = device(&d);
    let mut store = store();
    let refs = [
        pending(recipe(98), None),
        pending(recipe(99), None),
        pending(recipe(1), None),
    ];
    let error = unsafe {
        store
            .compile_pending_with_threads(&device, refs.iter(), 2)
            .unwrap_err()
    };
    assert_eq!(error, "graphics pipeline: ERROR_OUT_OF_DEVICE_MEMORY");
    assert_eq!(store.stats.pipeline_failures, 2);
    assert_eq!(store.stats.pipelines_created, 1);
    assert_eq!(
        d.destroyed.load(SeqCst),
        2,
        "partial error handles must be freed"
    );
    assert!(
        !store.failed.contains_key(&recipe(98).key()),
        "transient failure stays transient"
    );
    assert!(store.failed.contains_key(&recipe(99).key()));
    assert_eq!(
        unsafe {
            store
                .compile_pending_with_threads(&device, refs.iter(), 2)
                .unwrap_err()
        },
        error
    );
    assert_eq!(d.calls.lock().unwrap().len(), 3);
}
#[test]
fn fallback_reuses_another_primary_without_duplicate_creation_or_lost_handle() {
    fn spill(_: &[u32]) -> Result<Vec<u32>, String> {
        Ok(vec![1])
    }
    let d = Driver::default();
    let device = device(&d);
    let mut store = store();
    // Pre-register modules exactly as prepare does, then let the refused first
    // request spill to the second request's already compiled primary.
    unsafe {
        store.shader(&device, &[99]).unwrap();
        store.shader(&device, &[1]).unwrap();
    }
    let refs = [pending(recipe(99), Some(spill)), pending(recipe(1), None)];
    unsafe {
        store
            .compile_pending_with_threads(&device, refs.iter(), 2)
            .unwrap()
    };
    assert_eq!(refs[0].handle(), refs[1].handle());
    assert_eq!(d.calls.lock().unwrap().len(), 2);
    assert_eq!(store.stats.pipelines_created, 1);
    assert_eq!(store.stats.spill_attempts, 1);
    assert_eq!(d.destroyed.load(SeqCst), 1);
}
#[test]
fn workers_are_bounded_and_actually_overlap() {
    use std::sync::{Condvar, Mutex};
    let active = AtomicUsize::new(0);
    let peak = AtomicUsize::new(0);
    let gate = (Mutex::new(0), Condvar::new());
    let results = scoped_map(&[0, 1, 2, 3, 4, 5], 2, |i| {
        let n = active.fetch_add(1, SeqCst) + 1;
        peak.fetch_max(n, SeqCst);
        if *i < 2 {
            let mut arrived = gate.0.lock().unwrap();
            *arrived += 1;
            gate.1.notify_all();
            let (_guard, timeout) = gate
                .1
                .wait_timeout_while(arrived, std::time::Duration::from_secs(2), |n| *n < 2)
                .unwrap();
            assert!(!timeout.timed_out(), "two workers must enter concurrently");
        }
        active.fetch_sub(1, SeqCst);
        i * 2
    });
    assert_eq!(peak.load(SeqCst), 2);
    assert_eq!(results, [0, 2, 4, 6, 8, 10]);
    for (available, requested, expected) in [
        (1, None, 1),
        (2, None, 1),
        (6, None, 4),
        (64, None, 4),
        (6, Some("1"), 1),
        (6, Some("2"), 2),
        (6, Some("99"), 4),
        (2, Some("4"), 1),
        (6, Some("0"), 4),
        (6, Some("bad"), 4),
    ] {
        assert_eq!(thread_limit(available, requested), expected);
    }
}

#[test]
fn configured_one_thread_uses_the_original_immediate_order_and_first_error() {
    let d = Driver::default();
    let device = device(&d);
    let mut store = store();
    store.compile_threads = 1;
    for (index, module) in [3, 1, 3, 2].into_iter().enumerate() {
        let words = [module];
        let info = draw_info(&words);
        let r = unsafe {
            store
                .request_graphics(&device, recipe(module as u64), &info, None, true)
                .unwrap()
        };
        assert!(matches!(r, PipelineRef::Ready(_)));
        assert_eq!(d.calls.lock().unwrap().len(), [1, 2, 2, 3][index]);
    }
    let error = unsafe {
        store
            .request_graphics(&device, recipe(98), &draw_info(&[98]), None, true)
            .unwrap_err()
    };
    assert_eq!(error, "graphics pipeline: ERROR_OUT_OF_DEVICE_MEMORY");
    assert_eq!(
        *d.calls.lock().unwrap(),
        [3, 1, 2, 98].map(|m| CompileKey::Graphics(recipe(m).key()))
    );
    assert_eq!(store.stats.compile_us, store.stats.compile_sum_us);
}

#[test]
fn spawn_failure_drains_on_caller_and_joins_started_workers_once() {
    for fail_at in [0, 1] {
        let caller = std::thread::current().id();
        let calls: Mutex<Vec<_>> = Mutex::new(Vec::new());
        let gate = std::sync::Barrier::new(2);
        let results = scoped_map_with_spawn(
            &[0, 1, 2, 3, 4],
            3,
            |i| {
                calls
                    .lock()
                    .unwrap()
                    .push((*i, std::thread::current().id()));
                // After one successful spawn, neither participant can drain
                // the queue until both the worker and fallback caller enter.
                if fail_at == 1 && *i < 2 {
                    gate.wait();
                }
                if *i == 2 {
                    Err("compile failure")
                } else {
                    Ok(i * 2)
                }
            },
            |worker| {
                if worker == fail_at {
                    Err(std::io::Error::from(std::io::ErrorKind::WouldBlock))
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(
            results,
            [Ok(0), Ok(2), Err("compile failure"), Ok(6), Ok(8)]
        );
        let calls = calls.into_inner().unwrap();
        assert_eq!(calls.len(), 5);
        assert!(calls.iter().any(|(_, id)| *id == caller));
        assert_eq!(
            calls.iter().map(|(i, _)| *i).collect::<HashSet<_>>().len(),
            5
        );
        if fail_at == 0 {
            assert!(calls.iter().all(|(_, id)| *id == caller));
        } else {
            assert!(calls.iter().any(|(_, id)| *id != caller));
        }
    }
}

#[test]
fn spawn_failure_still_publishes_successes_errors_and_cleans_partial_handles() {
    for fail_at in [0, 1] {
        let d = Driver::default();
        let device = device(&d);
        let mut store = store();
        let refs = [
            pending(recipe(1), None),
            pending(recipe(98), None),
            pending(recipe(2), None),
        ];
        let error = unsafe {
            store
                .compile_pending_with_spawn(&device, refs.iter(), 3, |worker| {
                    if worker == fail_at {
                        Err(std::io::Error::from(std::io::ErrorKind::WouldBlock))
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err()
        };
        assert_eq!(error, "graphics pipeline: ERROR_OUT_OF_DEVICE_MEMORY");
        assert_ne!(refs[0].handle(), refs[2].handle());
        assert_eq!(refs[1].error(), Some(error.as_str()));
        assert_eq!(d.calls.lock().unwrap().len(), 3);
        assert_eq!(d.destroyed.load(SeqCst), 1);
        assert_eq!(store.stats.pipelines_created, 2);
        unsafe {
            store
                .compile_pending_with_threads(&device, refs.iter(), 2)
                .unwrap_err();
        }
        assert_eq!(d.calls.lock().unwrap().len(), 3, "no transient retries");
    }
}

#[test]
fn repeated_compute_requests_intern_before_retaining_shader_copies() {
    let d = Driver::default();
    let device = device(&d);
    let mut store = store();
    store.compile_threads = 2;
    let words = vec![3; 56_184]; // size of the board's cold prepass
    let layout = vk::PipelineLayout::from_raw(1);
    let refs: Vec<_> = (0..256)
        .map(|_| unsafe {
            store
                .request_compute(&device, &words, layout, None, true)
                .unwrap()
        })
        .collect();
    let PipelineRef::Pending(first) = &refs[0] else {
        panic!("deferred")
    };
    for r in &refs {
        let PipelineRef::Pending(r) = r else {
            panic!("deferred")
        };
        assert!(
            Arc::ptr_eq(first, r),
            "draws must share the complete request and SPIR-V owner"
        );
    }
    assert_eq!(store.pending_compute.len(), 1);
    assert_eq!(store.stats.pipelines_created, 0);
    unsafe {
        store
            .compile_pending_with_threads(&device, refs.iter(), 2)
            .unwrap();
    }
    assert_eq!(d.calls.lock().unwrap().len(), 1);
    assert_eq!(store.stats.compute_pipeline_hits, 255);
    assert!(refs.iter().all(|r| r.handle() == refs[0].handle()));
    drop(refs);
    store.begin_submit();
    assert!(
        store.pending_compute.is_empty(),
        "dead weak entries must not accumulate across submits"
    );
    let later = unsafe {
        store
            .request_compute(&device, &words, layout, None, true)
            .unwrap()
    };
    assert!(matches!(later, PipelineRef::Ready(_)));
}

#[test]
fn dynamic_blend_collapses_blend_variants_and_static_fallback_keeps_them_distinct() {
    for dynamic in [false, true] {
        let d = Driver::default();
        let device = device(&d);
        let mut store = store();
        store.compile_threads = 2;
        let mut a = draw_info(&[1]);
        let mut b = draw_info(&[1]);
        a.blend.0 = vk::PipelineColorBlendAttachmentState::default()
            .blend_enable(true)
            .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
            .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .color_blend_op(vk::BlendOp::ADD)
            .src_alpha_blend_factor(vk::BlendFactor::ONE)
            .dst_alpha_blend_factor(vk::BlendFactor::ZERO)
            .alpha_blend_op(vk::BlendOp::SUBTRACT);
        a.write_mask = 15;
        b.blend.0 = vk::PipelineColorBlendAttachmentState::default();
        b.write_mask = 5;
        b.blend_constants = [0.25, 0.5, 0.75, 1.];
        let make = |info| {
            GraphicsRecipe::new(
                info,
                [vk::ShaderModule::from_raw(1); 2],
                vk::PipelineLayout::from_raw(1),
                vk::RenderPass::from_raw(1),
                vk::Format::B8G8R8A8_UNORM,
                dynamic,
                None,
            )
        };
        let (ar, br) = (make(&a), make(&b));
        assert_eq!(ar.key() == br.key(), dynamic);
        let mut other = ar.clone();
        other.cull = vk::CullModeFlags::BACK.as_raw();
        assert_ne!(ar.key(), other.key(), "non-blend state still participates");
        let refs = [
            unsafe { store.request_graphics(&device, ar, &a, None, true).unwrap() },
            unsafe { store.request_graphics(&device, br, &b, None, true).unwrap() },
        ];
        unsafe {
            store
                .compile_pending_with_threads(&device, refs.iter(), 2)
                .unwrap();
        }
        assert_eq!(refs[0].handle() == refs[1].handle(), dynamic);
        assert_eq!(d.calls.lock().unwrap().len(), if dynamic { 1 } else { 2 });
    }
}

#[test]
fn pipeline_key_diagnostics_are_opt_in_and_name_the_nearest_same_module_split() {
    const CHILD: &str = "OPGPU_TEST_PIPELINE_KEY_PROFILE";
    if std::env::var_os(CHILD).is_some() {
        crate::Vk::log_dynamic_blend(
            true,
            &vk::PhysicalDeviceExtendedDynamicState3FeaturesEXT::default()
                .extended_dynamic_state3_color_blend_enable(true)
                .extended_dynamic_state3_color_write_mask(true),
            false,
        );
        let d = Driver::default();
        let device = device(&d);
        let mut store = store();
        store.diagnostics = diagnostics::PipelineDiagnostics::from_env();
        let mut a = recipe(1);
        a.dynamic_blend = true;
        let mut b = a.clone();
        b.cull = vk::CullModeFlags::BACK.as_raw();
        b.clockwise = true;
        let mut c = a.clone();
        c.raster_discard = true;
        // The last pipeline has a different module set. It must not be a
        // candidate even though its non-shader fields match the next recipe.
        let mut unrelated = c.clone();
        unrelated.modules = [vk::ShaderModule::from_raw(2); 2];
        unrelated.dynamic_blend = false;
        for r in [a, b, unrelated] {
            let key = r.key();
            r.with_info(|infos| unsafe { store.pipeline(&device, key, infos).unwrap() });
        }
        // Deferred publication must compare against all existing keys, not
        // just the last key. Duplicate requests and replay create no log line.
        let refs = [pending(c.clone(), None), pending(c, None)];
        unsafe {
            store
                .compile_pending_with_threads(&device, refs.iter(), 2)
                .unwrap();
            store
                .compile_pending_with_threads(&device, refs.iter(), 2)
                .unwrap();
            let module = store.shader(&device, &[3]).unwrap();
            for layout in [1, 2, 2] {
                store
                    .vertex_compute_pipeline_primary(
                        &device,
                        module,
                        vk::PipelineLayout::from_raw(layout),
                        None,
                    )
                    .unwrap();
            }
        }
        assert_eq!(store.stats.pipelines_created, 6);
        return;
    }
    for enabled in [false, true] {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "pipeline::batch::tests::pipeline_key_diagnostics_are_opt_in_and_name_the_nearest_same_module_split", "--nocapture"])
            .env(CHILD, "1")
            .env_remove("OPGPU_PROFILE_SYNC");
        if enabled {
            command.env("OPGPU_PROFILE_SYNC", "1");
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        let blend_lines: Vec<_> = stderr
            .lines()
            .filter(|l| l.starts_with("opgpu: dynamic_blend "))
            .collect();
        assert_eq!(blend_lines.len(), usize::from(enabled), "{stderr}");
        if enabled {
            assert_eq!(blend_lines[0], "opgpu: dynamic_blend extension=true color_blend_enable=true color_blend_equation=false color_write_mask=true enabled=false");
        }
        let lines: Vec<_> = stderr
            .lines()
            .filter(|l| l.contains("phase=pipeline_key "))
            .collect();
        assert_eq!(lines.len(), if enabled { 6 } else { 0 }, "{stderr}");
        if enabled {
            assert!(lines[0].contains("ordinal=1 kind=graphics"));
            assert!(lines[0].contains("COLOR_BLEND_ENABLE_EXT"));
            assert!(lines[0].contains("COLOR_BLEND_EQUATION_EXT"));
            assert!(lines[0].contains("COLOR_WRITE_MASK_EXT"));
            assert!(lines[0].contains("nearest=none diff=[no_same_modules]"));
            assert!(
                lines[1].contains(
                    "nearest=1 diff=[raster.cull_mode:0x0->0x2,raster.front_face:0x0->0x1]"
                ),
                "{}",
                lines[1]
            );
            assert!(lines[2].contains("nearest=none diff=[no_same_modules]"));
            assert!(lines[2].contains(
                "dynamic=[VIEWPORT, SCISSOR, BLEND_CONSTANTS, STENCIL_REFERENCE, DEPTH_BIAS]"
            ));
            assert!(lines[3].contains("ordinal=4"));
            assert!(lines[3].contains("nearest=1 diff=[raster.discard:0x0->0x1]"));
            assert!(lines[4].contains("kind=vertex_prepass dynamic=[] nearest=none"));
            assert!(lines[5].contains("nearest=5 diff=[layout:0x1->0x2]"));
        }
    }
}

#[test]
fn mrt_keys_append_attachment_formats_and_leave_single_target_keys_unchanged() {
    let a = draw_info(&[1]);
    let make = |mrt, dynamic| {
        GraphicsRecipe::new(
            &a,
            [vk::ShaderModule::from_raw(1); 2],
            vk::PipelineLayout::from_raw(1),
            vk::RenderPass::from_raw(1),
            vk::Format::B8G8R8A8_UNORM,
            dynamic,
            mrt,
        )
    };
    let layout = |formats: Vec<vk::Format>| {
        let blend = vec![
            vk::PipelineColorBlendAttachmentState::default()
                .color_write_mask(vk::ColorComponentFlags::RGBA);
            formats.len()
        ];
        Some(Arc::new(MrtLayout { formats, blend }))
    };
    for dynamic in [false, true] {
        let single = make(None, dynamic);
        let fields: BTreeMap<_, _> = single.key().field_values().unwrap().into_iter().collect();
        assert!(!fields.keys().any(|k| k.starts_with("colour_attachment")));
        assert_eq!(fields["blend.attachment_count"], 1);
        let formats = vec![
            vk::Format::B8G8R8A8_UNORM,
            vk::Format::UNDEFINED,
            vk::Format::R16G16B16A16_SFLOAT,
        ];
        let mrt = make(layout(formats.clone()), dynamic);
        let key = mrt.key();
        assert_ne!(key, single.key());
        let fields: BTreeMap<_, _> = key.field_values().unwrap().into_iter().collect();
        assert_eq!(fields["blend.attachment_count"], 3);
        for (i, f) in formats.iter().enumerate() {
            assert_eq!(fields[&format!("colour_attachment.{i}")], f.as_raw() as u64);
        }
        // A different attachment list is a different pipeline.
        let other = make(
            layout(vec![vk::Format::B8G8R8A8_UNORM, vk::Format::R32_SFLOAT]),
            dynamic,
        );
        assert_ne!(other.key(), key);
    }
}

#[test]
fn blend_only_keys_keep_the_fixed_attachment_contract_and_other_state_distinctions() {
    let a = draw_info(&[1]);
    let make = |info, dynamic| {
        GraphicsRecipe::new(
            info,
            [vk::ShaderModule::from_raw(1); 2],
            vk::PipelineLayout::from_raw(1),
            vk::RenderPass::from_raw(1),
            vk::Format::B8G8R8A8_UNORM,
            dynamic,
            None,
        )
    };
    let r = make(&a, true);
    let fields: BTreeMap<_, _> = r.key().field_values().unwrap().into_iter().collect();
    for (name, value) in [
        ("colour_format", vk::Format::B8G8R8A8_UNORM.as_raw() as u64),
        ("blend.attachment_count", 1),
        ("blend.logic_enable", 0),
        ("blend.logic_op", 0),
        ("ms.alpha_to_coverage", 0),
        ("blend.0.write_mask", 0),
    ] {
        assert_eq!(fields[name], value, "{name}");
    }
    assert!(!fields.keys().any(|k| k.starts_with("blend.1.")));
    let mut same_contract = r.clone();
    same_contract.renderpass = vk::RenderPass::from_raw(22);
    same_contract.layout = vk::PipelineLayout::from_raw(22);
    assert_eq!(
        r.key(),
        same_contract.key(),
        "compatible handles are not identity"
    );
    for (name, changed) in [
        ("colour_format", {
            let mut r = r.clone();
            r.colour_format = vk::Format::R16G16B16A16_SFLOAT;
            r
        }),
        ("depth_format", {
            let mut r = r.clone();
            r.depth_format = Some(vk::Format::D32_SFLOAT);
            r
        }),
        ("depth.test", {
            let mut r = r.clone();
            r.depth_test = true;
            r
        }),
        ("depth.write", {
            let mut r = r.clone();
            r.depth_write = true;
            r
        }),
        ("depth.compare", {
            let mut r = r.clone();
            r.depth_compare = 1;
            r
        }),
        ("stencil.test", {
            let mut r = r.clone();
            r.stencil.enabled = true;
            r
        }),
        ("textures.ps", {
            let mut r = r.clone();
            r.counts[1] = 2;
            r
        }),
    ] {
        let changed: BTreeMap<_, _> = changed.key().field_values().unwrap().into_iter().collect();
        assert_ne!(fields[name], changed[name], "{name}");
        assert_eq!(
            fields
                .iter()
                .filter(|(k, v)| changed.get(*k) != Some(*v))
                .count(),
            1
        );
    }
    let mut b = draw_info(&[1]);
    b.write_mask = 15;
    // Disabling blending does not disable color writes. In the static path
    // these masks must remain distinct even though blend_enable is false.
    assert_ne!(make(&a, false).key(), make(&b, false).key());
    assert_eq!(make(&a, true).key(), make(&b, true).key());
    let mut c = draw_info(&[1]);
    c.blend_constants = [1.; 4];
    assert_eq!(make(&a, false).key(), make(&c, false).key());
}

#[test]
fn dynamic_blend_requires_extension_and_all_three_features() {
    for extension in [false, true] {
        for bits in 0..8 {
            let features = vk::PhysicalDeviceExtendedDynamicState3FeaturesEXT::default()
                .extended_dynamic_state3_color_blend_enable(bits & 1 != 0)
                .extended_dynamic_state3_color_blend_equation(bits & 2 != 0)
                .extended_dynamic_state3_color_write_mask(bits & 4 != 0);
            assert_eq!(
                dynamic_blend_supported(extension, &features),
                extension && bits == 7
            );
        }
    }
}

#[test]
fn cold_eager_prefix_and_later_graphics_and_prepass_join_one_compile_phase() {
    let d = Driver {
        overlap: Some((Mutex::new(0), std::sync::Condvar::new(), 4)),
        ..Driver::default()
    };
    let mut gpu = crate::lifetime_tests::gpu();
    let device = device(&d);
    // Only compilation uses this mock table. No recording/submission occurs
    // until all keys have been collected and compiled; warm admission is then
    // verified independently of the driver's command execution callbacks.
    let original = std::mem::replace(
        &mut Arc::get_mut(&mut gpu.shared).unwrap().device,
        device.clone(),
    );
    {
        let mut store = gpu.pipelines.lock().unwrap();
        store.compile_threads = 4;
        store.driver = vk::PipelineCache::from_raw(77);
    }
    let command = |pipeline, vertex_prepass| crate::Command::Draw {
        prepared: crate::Prepared {
            blend: Default::default(),
            mrt_blend: None,
            blend_constants: [0.; 4],
            stencil_reference: [0; 2],
            depth_bounds: None,
            profile_key: 0,
            guest_key: 0,
            textures: None,
            pipeline,
            layout: vk::PipelineLayout::from_raw(1),
            viewport: Default::default(),
            scissor: Default::default(),
            push: [0; 96],
            count: 3,
            instances: 1,
            vertex_prepass,
            launch: None,
        },
        source: vk::Image::null(),
        image: vk::Image::null(),
        renderpass: vk::RenderPass::null(),
        framebuffer: vk::Framebuffer::null(),
        width: 1,
        height: 1,
        status: (vk::Buffer::null(), 0),
        depth_image: None,
    };
    gpu.set_deferred(true);
    gpu.lane
        .batch
        .lock()
        .unwrap()
        .commands
        .push(command(pending(recipe(1), None), None));
    gpu.seal_interval(0, [None, None], None, false).unwrap();
    assert!(!gpu.eager_submission_ready(crate::EagerSubmit::All));
    assert_eq!(gpu.submit_sealed(crate::EagerSubmit::All), 0);
    assert!(
        d.calls.lock().unwrap().is_empty(),
        "the slow vertex must not compile alone"
    );
    let prepass = unsafe {
        gpu.pipelines
            .lock()
            .unwrap()
            .request_compute(&device, &[4], vk::PipelineLayout::from_raw(1), None, true)
            .unwrap()
    };
    gpu.lane.batch.lock().unwrap().commands.extend([
        command(
            pending(recipe(2), None),
            Some(crate::VertexPrepass {
                device: original.clone(),
                output: Default::default(),
                pipeline: prepass,
                layout: vk::PipelineLayout::from_raw(1),
                groups: 1,
                instances: 1,
            }),
        ),
        command(pending(recipe(3), None), None),
    ]);
    gpu.seal_interval(0, [None, None], None, false).unwrap();
    assert!(!gpu.eager_submission_ready(crate::EagerSubmit::All));
    assert!(d.calls.lock().unwrap().is_empty());
    gpu.compile_batch_pipelines(gpu.lane.batch.lock().unwrap().recorded_commands())
        .unwrap();
    assert_eq!(d.calls.lock().unwrap().len(), 4);
    assert_eq!(
        d.overlap_timeouts.load(SeqCst),
        0,
        "all three graphics pipelines and the compute prepass must enter the driver concurrently"
    );
    assert_eq!(gpu.pipelines.lock().unwrap().compilations.len(), 4);
    assert!(
        gpu.eager_submission_ready(crate::EagerSubmit::All),
        "warm eager behavior is retained"
    );
    gpu.compile_batch_pipelines(gpu.lane.batch.lock().unwrap().recorded_commands())
        .unwrap();
    assert_eq!(
        d.calls.lock().unwrap().len(),
        4,
        "recording check cannot recompile"
    );
    // Drop only private, unrecorded commands and restore the lifetime driver's
    // table before returning its fixture.
    gpu.lane.batch.lock().unwrap().sealed.clear();
    Arc::get_mut(&mut gpu.shared).unwrap().device = original;
}

/// S35 ln19: the depth-bounds test is a pipeline bit with dynamic bounds.
/// Pipelines without it keep their exact create info; ranges never split keys.
#[test]
fn depth_bounds_are_dynamic_and_leave_other_pipelines_unchanged() {
    let words = [1];
    let pixels = [0u8; 4];
    let depth = |bounds| crate::DepthBuffer {
        pixels: &pixels,
        tiling: None,
        compare: 7,
        test: false,
        write: false,
        format: crate::DepthFormat::D16,
        stencil: Default::default(),
        bounds,
    };
    let make = |bounds: Option<Option<[f32; 2]>>| {
        let mut info = draw_info(&words);
        info.depth_buffer = bounds.map(depth);
        GraphicsRecipe::new(
            &info,
            [vk::ShaderModule::from_raw(1); 2],
            vk::PipelineLayout::from_raw(1),
            vk::RenderPass::from_raw(1),
            vk::Format::B8G8R8A8_UNORM,
            false,
            None,
        )
    };
    let plain = make(Some(None));
    let a = make(Some(Some([0.25, 0.5])));
    let b = make(Some(Some([0.0, 1.0])));
    assert_eq!(a.key(), b.key(), "bound values are dynamic state");
    assert_ne!(a.key(), plain.key());
    let states = |r: &GraphicsRecipe| {
        r.with_info(|infos| unsafe {
            let d = &*infos[0].p_dynamic_state;
            let z = &*infos[0].p_depth_stencil_state;
            (
                std::slice::from_raw_parts(d.p_dynamic_states, d.dynamic_state_count as usize)
                    .to_vec(),
                z.depth_bounds_test_enable,
                (z.min_depth_bounds, z.max_depth_bounds),
            )
        })
    };
    let base = vec![
        vk::DynamicState::VIEWPORT,
        vk::DynamicState::SCISSOR,
        vk::DynamicState::BLEND_CONSTANTS,
        vk::DynamicState::STENCIL_REFERENCE,
        vk::DynamicState::DEPTH_BIAS,
    ];
    assert_eq!(states(&plain), (base.clone(), 0, (0.0, 0.0)));
    assert_eq!(states(&make(None)), (base.clone(), 0, (0.0, 0.0)));
    let mut with = base;
    with.push(vk::DynamicState::DEPTH_BOUNDS);
    assert_eq!(states(&a), (with, 1, (0.0, 0.0)));

    for mut recipe in [make(None), plain, a] {
        for dynamic_blend in [false, true] {
            recipe.dynamic_blend = dynamic_blend;
            let mut expected = vec![
                vk::DynamicState::VIEWPORT,
                vk::DynamicState::SCISSOR,
                vk::DynamicState::BLEND_CONSTANTS,
                vk::DynamicState::STENCIL_REFERENCE,
                vk::DynamicState::DEPTH_BIAS,
            ];
            if dynamic_blend {
                expected.extend([
                    vk::DynamicState::COLOR_BLEND_ENABLE_EXT,
                    vk::DynamicState::COLOR_BLEND_EQUATION_EXT,
                    vk::DynamicState::COLOR_WRITE_MASK_EXT,
                ]);
            }
            if recipe.depth_bounds {
                expected.push(vk::DynamicState::DEPTH_BOUNDS);
            }
            assert_eq!(states(&recipe).0, expected);
            assert_eq!(
                crate::batch::interval_contract_tests::allocations(|| {
                    // A warm hit reconstructs create infos twice. Observe
                    // those infos without allocating in the callback.
                    for _ in 0..2 {
                        recipe.with_info(|infos| {
                            std::hint::black_box(infos);
                        });
                    }
                }),
                0,
                "with_info must keep dynamic states on the stack"
            );
        }
    }
}
