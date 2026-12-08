// SPDX-License-Identifier: BSD-2-Clause
use opgpu_runtime::{
    clock::{HostClock, POLICY},
    dump::Dump,
    fixture, Event, Log, PageImages, Runtime, Sink,
};

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod window;

#[derive(Default)]
struct Output {
    seq: u32,
}

fn frame_interval(milliseconds: Option<u64>, window: bool) -> std::time::Duration {
    // Window observation must keep up with any display refresh rate. File-only
    // capture retains its conservative default; zero disables rate limiting.
    std::time::Duration::from_millis(milliseconds.unwrap_or(if window { 0 } else { 1000 }))
}

impl Sink for Output {
    fn event(&mut self, event: Event) {
        self.seq = self.seq.wrapping_add(1);
        match event {
            Event::Label{ctx,va,value,width,int_sel}=>println!("LABEL seq={} ctx={ctx} va={va:#x} width={width} value={value:#x} int_sel={int_sel}",self.seq),
            Event::SubmitComplete{ctx,submit_id}=>println!("SUBMIT_COMPLETE seq={} ctx={ctx} submit_id={submit_id}",self.seq),
            Event::FlipDone{ctx,videoout,buffer_index,flip_arg}=>println!("FLIP_DONE seq={} ctx={ctx} videoout={videoout} index={buffer_index} arg={flip_arg:#x}",self.seq),
            Event::Error{ctx,submit_id,fault}=>println!("ERROR seq={} ctx={ctx} submit_id={submit_id} code={} {fault}",self.seq,fault.code()),
        }
    }
    fn log(&mut self, l: Log) {
        let name = l
            .opcode
            .and_then(opgpu_pm4::opcode::name)
            .unwrap_or("padding/state");
        println!("{} ctx={} submit_id={} ib={} kind={} depth={} packet_va={:#x} opcode={} selectors={:?}",
            l.action,l.ctx,l.submit_id,l.ib_index,l.kind,l.depth,l.packet_va,name,l.selectors);
    }
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mode = opgpu_gcn_spirv::FloatMode::global()?;
    eprintln!("opgpu: OPGPU_FLOAT={}", mode.name());
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "inventory") {
        if args.len() < 4 || args[1] != "--output" {
            return Err("usage: opgpu inventory --output summary.json <run-dir|opgpu-ibs|capture.opgpdump>...".into());
        }
        return opgpu_runtime::inventory::offline(
            &args[3..].iter().map(Into::into).collect::<Vec<_>>(),
            args[2].clone().into(),
        );
    }
    if args == ["capabilities"] {
        // Build capability only: driver/device/udmabuf access is qualified at startup.
        println!("ram_memfd_dma_buf={}", cfg!(target_os = "linux"));
        return Ok(());
    }
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("opgpu inventory --output summary.json <run-dir|opgpu-ibs|capture.opgpdump>...\nLive inventory: OPGPU_INVENTORY=/path/to/gpu-requirements.json (unset by default).\nOPGPU_DISCOVERY=1 skips GPU admission gaps; output is not faithful (default inventory: ./gpu-requirements.json).\nopgpu vhost (--draws|--no-draw) (--fd FD|--socket PATH) [--window] [--pad-input keyboard] [--frame-interval-ms N]\nPer-output sampling: N=0 is uncapped (window default); file-only default=1000 ms.\n{}",opgpu_runtime::input::HELP);
        return Ok(());
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    if args == ["window-test"] {
        return window::run(None, |tx| {
            let tx = tx.unwrap();
            let r = opgpu_runtime::display::Registration {
                videoout: 0,
                index: 0,
                va: 0,
                width: 320,
                height: 180,
                pitch: 320,
                format: opgpu_runtime::scanout::RGBA8_SRGB,
                tiling: 0,
            };
            for _ in 0..90 {
                let rgba = (0..r.width * r.height)
                    .flat_map(|i| match i % r.width / 80 {
                        0 => [255, 0, 0, 255],
                        1 => [0, 255, 0, 255],
                        2 => [0, 0, 255, 255],
                        _ => [128, 128, 128, 255],
                    })
                    .collect();
                let _ = tx.try_send(opgpu_runtime::scanout::Frame {
                    ctx: 0,
                    registration: r,
                    rgba,
                });
                std::thread::sleep(std::time::Duration::from_millis(33));
            }
            Ok(())
        })
        .and_then(|presented| {
            if presented == 0 {
                Err("window-test presented no frames".into())
            } else {
                Ok(())
            }
        });
    }
    if args.first().is_some_and(|a| a == "vhost") {
        let verbose = if let Some(index) = args.iter().position(|arg| arg == "--verbose") {
            args.remove(index);
            true
        } else {
            false
        };
        let draws_enabled = args.get(1).map(String::as_str) == Some("--draws");
        let mut option = |name: &str| -> Result<Option<String>, Box<dyn std::error::Error>> {
            if let Some(index) = args.iter().position(|arg| arg == name) {
                if index < 4 || index + 1 >= args.len() {
                    return Err(format!("{name} requires a value").into());
                }
                args.remove(index);
                Ok(Some(args.remove(index)))
            } else {
                Ok(None)
            }
        };
        let selector = option("--capture-draw-class")?;
        let capture_window = option("--capture-window")?
            .map(|s| s.parse::<opgpu_runtime::capture::WindowSelection>())
            .transpose()?;
        let capture_budget = option("--capture-window-bytes")?
            .map(|s| s.parse::<u64>())
            .transpose()?;
        if capture_budget == Some(0) || (capture_budget.is_some() && capture_window.is_none()) {
            return Err(
                "--capture-window-bytes requires --capture-window and a positive byte budget"
                    .into(),
            );
        }
        if capture_window.is_some() && !draws_enabled {
            return Err(
                "--capture-window requires --draws to prove the first executed draw".into(),
            );
        }
        let after_submit = option("--capture-after-submit")?
            .map(|s| s.parse::<u64>())
            .transpose()?;
        if selector
            .as_deref()
            .is_some_and(|s| !matches!(s, "rectangles" | "textures"))
        {
            return Err("--capture-draw-class requires rectangles or textures".into());
        }
        let capture = option("--capture")?
            .map(|directory| opgpu_runtime::capture::Capture::new(directory.into()))
            .transpose()?;
        if (selector.is_some() || after_submit.is_some() || capture_window.is_some())
            && capture.is_none()
        {
            return Err(
                "--capture-draw-class/--capture-after-submit/--capture-window requires --capture DIR".into(),
            );
        }
        // OPGPU_CAPTURE_IB_CTX=N records only context N's IBs (S35 diagnostics).
        let ib_context = std::env::var("OPGPU_CAPTURE_IB_CTX")
            .ok()
            .map(|v| v.parse::<u32>())
            .transpose()
            .map_err(|_| "OPGPU_CAPTURE_IB_CTX requires a context number")?;
        let capture = capture.map(|c| {
            let c = c.after_submit(after_submit.unwrap_or(0));
            let c = match ib_context {
                Some(ctx) => c.ib_context(ctx),
                None => c,
            };
            let c = if let Some(range) = capture_window {
                c.with_window(range, capture_budget.unwrap_or(4 * 1024 * 1024 * 1024))
            } else {
                c
            };
            if selector.as_deref() == Some("textures") {
                c.select_textures()
            } else if selector.is_some() {
                c.select_rectangles()
            } else {
                c
            }
        });
        let pad_input = option("--pad-input")?;
        let frames = option("--frames")?.map(std::path::PathBuf::from);
        let interval = option("--frame-interval-ms")?
            .map(|s| s.parse::<u64>())
            .transpose()?;
        let window = if let Some(index) = args.iter().position(|arg| arg == "--window") {
            args.remove(index);
            true
        } else {
            false
        };
        if pad_input.as_deref().is_some_and(|p| p != "keyboard") {
            return Err("--pad-input requires keyboard".into());
        }
        if pad_input.as_deref() == Some("keyboard") && !window {
            return Err("keyboard pad input requires --window".into());
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            if pad_input.is_some() {
                return Err("host pad input requires macOS or Linux".into());
            }
            if window {
                return Err("--window requires macOS or Linux (Vulkan)".into());
            }
        }
        if interval.is_some() && frames.is_none() && !window {
            return Err("--frame-interval-ms requires --frames or --window (0 = uncapped)".into());
        }
        if !matches!(
            args.get(1).map(String::as_str),
            Some("--no-draw" | "--draws")
        ) || !matches!(args.get(2).map(String::as_str), Some("--socket" | "--fd"))
            || !(args.len() == 4 || (args.len() == 5 && args[4] == "--poll"))
        {
            return Err(
                "usage: opgpu vhost (--no-draw | --draws) (--socket PATH | --fd FD) [--poll] [--verbose] [--capture DIR] [--capture-draw-class rectangles|textures] [--capture-after-submit N] [--capture-window START:COUNT[@CTX][,START:COUNT@CTX]] [--capture-window-bytes N] [--frames DIR] [--frame-interval-ms N] [--window] [--pad-input keyboard]"
                    .into(),
            );
        }
        let pad = pad_input
            .as_ref()
            .map(|_| opgpu_vhost::pad::Source::default());
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let keyboard = if pad_input.as_deref() == Some("keyboard") {
            Some(opgpu_runtime::input::Keyboard::new(pad.clone().unwrap()))
        } else {
            None
        };
        println!(
            "opgpu protocol=1 mode={} transport=vhost; {POLICY}; event bound={} nan=gcn",
            args[1].trim_start_matches("--"),
            opgpu_runtime::vhost::MAX_EVENTS
        );
        println!("{}", opgpu_runtime::display::POLICY);
        let mut backend = opgpu_runtime::vhost::Session::new(HostClock::default());
        if args[1] == "--draws" {
            let route = opgpu_runtime::compute_gpu::ComputeRoute::from_env()?;
            println!("opgpu: compute route={route:?}");
            backend.runtime.lane.draws = Some(
                opgpu_runtime::draw::DrawEngine::with_float_mode(mode).with_compute_route(route),
            );
        }
        backend.runtime.inventory = opgpu_runtime::inventory::Inventory::from_env()?;
        backend.pad = pad;
        backend.capture = capture;
        backend.verbose = verbose;
        let interval = frame_interval(interval, window);
        let launch = move |window_tx| -> Result<(), String> {
            if frames.is_some() || window {
                backend.presenter = Some(
                    opgpu_runtime::scanout::Presenter::new(frames, interval, window_tx)
                        .map_err(|e| e.to_string())?,
                );
                println!(
                    "opgpu: scanout enabled interval_ms={} worker=async queue=bounded drop=busy",
                    interval.as_millis()
                );
            }
            if args[2] == "--fd" {
                opgpu_vhost::run_backend_fd(
                    args[3].parse().map_err(|e| format!("fd: {e}"))?,
                    args.len() == 5,
                    backend,
                )
                .map_err(|e| e.to_string())
            } else {
                opgpu_vhost::run_backend(&args[3], args.len() == 5, backend)
                    .map_err(|e| e.to_string())
            }
        };
        if window {
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            window::run(keyboard, launch)?;
        } else {
            launch(None).map_err(std::io::Error::other)?;
        }
        return Ok(());
    }
    if !(args.len() == 2 || args.len() == 3)
        || args[0] != "replay"
        || !matches!(args[1].as_str(), "--no-draw" | "--draws")
    {
        return Err(
            "usage: opgpu replay (--no-draw | --draws) [synthetic-r86 | fixture.opgpdump]".into(),
        );
    }
    let mut clock = HostClock::default();
    let name = args.get(2).map(String::as_str).unwrap_or("synthetic-r86");
    let dump = if name == "synthetic-r86" {
        fixture::synthetic()
    } else {
        Dump::decode(&std::fs::read(name)?)?
    };
    println!(
        "opgpu protocol=1 mode={} transport=offline-replay fixture={name}",
        args[1].trim_start_matches("--")
    );
    println!("{POLICY}; original_queue=3 protocol_queue=0; EOP route=-14/0x41 (future adapter)");
    let mut runtime = Runtime::default();
    if args[1] == "--draws" {
        let route = opgpu_runtime::compute_gpu::ComputeRoute::from_env()?;
        runtime.lane.draws = Some(
            opgpu_runtime::draw::DrawEngine::with_float_mode(mode).with_compute_route(route),
        );
    }
    runtime.inventory = opgpu_runtime::inventory::Inventory::from_env()?;
    let result = dump.replay(
        &mut runtime,
        &mut PageImages::default(),
        &mut clock,
        &mut Output::default(),
    );
    if result.is_err() {
        println!("summary {:?}", runtime.last_summary);
    }
    let summaries = result?;
    for summary in summaries {
        println!("summary {summary:?}");
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("opgpu: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn window_sampling_defaults_to_uncapped_and_accepts_explicit_rates() {
        assert_eq!(frame_interval(None, true), Duration::ZERO);
        assert_eq!(frame_interval(None, false), Duration::from_secs(1));
        for window in [false, true] {
            assert_eq!(frame_interval(Some(0), window), Duration::ZERO);
            assert_eq!(frame_interval(Some(2), window), Duration::from_millis(2));
            assert_eq!(
                frame_interval(Some(500), window),
                Duration::from_millis(500)
            );
        }
    }
}
