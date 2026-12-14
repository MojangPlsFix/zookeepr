//! M0.S3 windowed spike. Modes (see `measure.sh`):
//! - `first-frame`: open the window, report time to the first painted and presented frame, quit.
//! - `idle --secs N`: open the window and stay idle; the runner samples /proc context switches.
//! - `bench --secs N`: full redraw of the 200x60 grid every frame (content shifts each frame).
//! - `tray --idle-secs N`: open, close the window, switch the platform to headless (zero-window
//!   tray-only mode), receive cross-thread events, settle, report RSS, idle N s, reopen, quit.
//! - `thief --secs N`: a small focused window from a second process, so the measured `idle`
//!   window is unfocused (WSLg focuses new windows even with `focus: false`).
//!
//! Wakeups are sampled in-process from /proc/self/task/*/status (voluntary + nonvoluntary context
//! switches of every thread); the sampling timer itself adds one wakeup per window.
//!
//! Every result is one `S3 <kind> key=value ...` line on stdout.

use std::{
    cell::RefCell,
    os::unix::process::CommandExt as _,
    path::Path,
    process::Command,
    rc::Rc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use futures::StreamExt as _;
use gpui::{
    App, AppContext as _, AsyncApp, BackgroundExecutor, Bounds, GraphicalEnvironment, QuitMode,
    Task, Window, WindowBounds, WindowHandle, WindowOptions, WindowingRequest, px, size,
};
use s3_gpui::{
    SpikeView, WINDOW_H, WINDOW_W,
    fixture::{self, FixtureView, Part},
    gpu_fds, init_logging, install_font_set, install_fonts, malloc_trim, percentile, report, report_mem,
    selected_adapter, smaps_report, switch_delta, thread_count, thread_switches,
};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    FirstFrame,
    Idle,
    Bench,
    Tray,
    Thief,
    Fixture,
}

struct Args {
    mode: Mode,
    secs: u64,
}

fn parse_args() -> Args {
    let mut args = std::env::args().skip(1);
    let mode = match args.next().as_deref() {
        Some("first-frame") => Mode::FirstFrame,
        Some("idle") => Mode::Idle,
        Some("bench") => Mode::Bench,
        Some("tray") => Mode::Tray,
        Some("thief") => Mode::Thief,
        Some("fixture") => Mode::Fixture,
        other => {
            eprintln!("usage: s3-gpui first-frame|idle|bench|tray|thief|fixture [--secs N]; got {other:?}");
            std::process::exit(2);
        }
    };
    let mut secs = match mode {
        Mode::Bench => 10,
        _ => 60,
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--secs" | "--idle-secs" => {
                secs = args.next().and_then(|v| v.parse().ok()).expect("--secs N");
            }
            other => panic!("unknown argument {other}"),
        }
    }
    Args { mode, secs }
}

fn realtime_ns() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
}

fn env_ns(key: &str) -> Option<u128> {
    std::env::var(key).ok()?.parse().ok()
}

/// Milliseconds since `S3_LAUNCH_NS` (realtime ns written by the runner just before exec), or since
/// `main` when unset.
fn since_launch_ms(main_start: Instant) -> f64 {
    match env_ns("S3_LAUNCH_NS") {
        Some(launch) => realtime_ns().saturating_sub(launch) as f64 / 1e6,
        None => main_start.elapsed().as_secs_f64() * 1e3,
    }
}

/// WSL only: re-executes this binary with the Dozen (D3D12) Vulkan ICD disabled, before any thread
/// exists. GPUI cannot use Dozen (wgpu hides it as non-conformant), but the Vulkan loader still
/// loads and probes it: ~400 ms of first frame, ~72 MiB of NVIDIA driver mappings and ~99 main-loop
/// wakeups/s. `std::env::set_var` is `unsafe` in edition 2024, so the variable goes into a fresh
/// exec instead. Any user-set loader driver filter wins and skips the re-exec.
fn reexec_without_dozen() {
    let wsl = std::env::var_os("WSL_DISTRO_NAME").is_some()
        || Path::new("/proc/sys/fs/binfmt_misc/WSLInterop").exists();
    let user_filter = ["VK_LOADER_DRIVERS_DISABLE", "VK_LOADER_DRIVERS_SELECT", "VK_DRIVER_FILES", "VK_ICD_FILENAMES"]
        .iter()
        .any(|key| std::env::var_os(key).is_some());
    if !wsl || user_filter || std::env::var_os("S3_NO_REEXEC").is_some() {
        return;
    }
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(error) => return eprintln!("s3-gpui: no current_exe, keeping Dozen: {error}"),
    };
    let mut args = std::env::args_os();
    let error = Command::new(exe)
        .arg0(args.next().unwrap_or_default())
        .args(args)
        .env("VK_LOADER_DRIVERS_DISABLE", "*dzn*")
        .env("S3_REEXEC_NS", realtime_ns().to_string())
        .exec();
    eprintln!("s3-gpui: re-exec without Dozen failed, keeping it: {error}");
}

/// Re-exec cost, reported by the re-executed process: the first process's whole life (runner exec
/// to its own exec, i.e. the time added to startup) and the second exec to `main`.
fn report_reexec(main_start: Instant) {
    let (Some(launch), Some(reexec)) = (env_ns("S3_LAUNCH_NS"), env_ns("S3_REEXEC_NS")) else {
        return;
    };
    let main_ns = realtime_ns() - main_start.elapsed().as_nanos();
    report(
        "reexec",
        &[
            ("added_ms", format!("{:.2}", reexec.saturating_sub(launch) as f64 / 1e6)),
            ("exec_to_main_ms", format!("{:.2}", main_ns.saturating_sub(reexec) as f64 / 1e6)),
        ],
    );
}

fn env_report(window: &Window, cx: &App) {
    let specs = window.gpu_specs();
    report(
        "env",
        &[
            ("compositor", format!("{:?}", cx.compositor_name())),
            ("wayland_display", format!("{:?}", std::env::var("WAYLAND_DISPLAY").unwrap_or_default())),
            ("display", format!("{:?}", std::env::var("DISPLAY").unwrap_or_default())),
            ("adapter", format!("{:?}", selected_adapter().unwrap_or_default())),
            (
                "gpu_device",
                format!("{:?}", specs.as_ref().map(|s| s.device_name.clone()).unwrap_or_default()),
            ),
            (
                "gpu_driver",
                format!(
                    "{:?}",
                    specs
                        .as_ref()
                        .map(|s| format!("{} {}", s.driver_name, s.driver_info))
                        .unwrap_or_default()
                ),
            ),
            (
                "software",
                specs.as_ref().map_or("unknown".into(), |s| s.is_software_emulated.to_string()),
            ),
            ("scale", window.scale_factor().to_string()),
            ("viewport", format!("{:?}", window.viewport_size())),
            ("active", window.is_window_active().to_string()),
        ],
    );
}

fn window_options(mode: Mode, cx: &App) -> WindowOptions {
    let window_size = if mode == Mode::Thief {
        size(px(420.), px(120.))
    } else {
        size(px(WINDOW_W), px(WINDOW_H))
    };
    let bounds = Bounds::centered(None, window_size, cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // Idle runs measure an unfocused window.
        focus: mode != Mode::Idle,
        show: true,
        // Bench measures renderer capacity; GPUI otherwise caps inactive windows at ~30 fps.
        inactive_frame_interval: if mode == Mode::Bench {
            None
        } else {
            WindowOptions::default().inactive_frame_interval
        },
        app_id: Some("zookeepr-s3-spike".into()),
        ..Default::default()
    }
}

fn open_spike_window(
    mode: Mode,
    main_start: Instant,
    cx: &mut App,
) -> Task<anyhow::Result<WindowHandle<SpikeView>>> {
    let options = window_options(mode, cx);
    cx.open_window(options, move |window, cx| {
        let subtitle = format!(
            "Geist 14 px UI text · JetBrains Mono 13/16 grid {}x{} · compositor {}",
            s3_gpui::COLS,
            s3_gpui::ROWS,
            cx.compositor_name()
        );
        let view = cx.new(|_| {
            SpikeView::new("zookeepr · M0.S3 GPUI 0.3.0 spike", subtitle, mode == Mode::Bench)
        });
        let frames = view.read(cx).frames.clone();
        // A runs at the first frame request (before the first draw); B, registered from A, runs at
        // the next frame request, i.e. after the first frame was presented and the compositor asked
        // for another.
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| {
                let presented_ms = since_launch_ms(main_start);
                let painted = frames.borrow().paints.first().copied();
                let painted_ms =
                    painted.map_or(f64::NAN, |p| presented_ms - p.elapsed().as_secs_f64() * 1e3);
                env_report(window, cx);
                report_mem(
                    "first-frame",
                    &[
                        ("painted_ms", format!("{painted_ms:.1}")),
                        ("presented_ms", format!("{presented_ms:.1}")),
                        ("gpu_fds", gpu_fds().to_string()),
                        ("threads", thread_count().to_string()),
                    ],
                );
                if mode == Mode::FirstFrame {
                    cx.quit();
                }
            });
        });
        view
    })
}

fn main() {
    reexec_without_dozen();
    let main_start = Instant::now();
    init_logging();
    report_reexec(main_start);
    let args = parse_args();
    // `S3_NO_A11Y=1` builds the app with AccessKit disabled, to attribute idle wakeups.
    let mut app = if std::env::var_os("S3_NO_A11Y").is_some() {
        gpui::Application::new_inaccessible(gpui_platform::current_platform(false))
    } else {
        gpui_platform::application()
    };
    if args.mode == Mode::Fixture {
        return run_fixture(app);
    }
    if args.mode == Mode::Tray {
        app = app.with_quit_mode(QuitMode::Explicit);
    }
    app.run(move |cx: &mut App| {
        let missing = install_fonts(cx);
        report("start", &[("pid", std::process::id().to_string())]);
        cx.observe_new::<SpikeView>(|_, window, cx| {
            let Some(window) = window else { return };
            cx.observe_window_activation(window, |_, window, _| {
                report("activation", &[("active", window.is_window_active().to_string())]);
            })
            .detach();
        })
        .detach();
        let open = open_spike_window(args.mode, main_start, cx);
        cx.activate(args.mode != Mode::Idle);
        let (mode, secs) = (args.mode, args.secs);
        cx.spawn(async move |cx: &mut AsyncApp| {
            let window = match open.await {
                Ok(window) => window,
                Err(error) => {
                    eprintln!("open_window failed: {error:#}");
                    std::process::exit(1);
                }
            };
            let executor = cx.background_executor().clone();
            match mode {
                Mode::FirstFrame | Mode::Fixture => {}
                Mode::Idle => {
                    executor.timer(Duration::from_secs(5)).await;
                    let paints = |cx: &mut AsyncApp| {
                        window
                            .update(cx, |view, _, _| view.frames.borrow().paints.len())
                            .unwrap_or(0)
                    };
                    for index in 1..=3 {
                        let before = thread_switches();
                        let paints_before = paints(cx);
                        executor.timer(Duration::from_secs(secs)).await;
                        let (total, top) = switch_delta(&before, &thread_switches());
                        let painted = paints(cx) - paints_before;
                        let active = window
                            .update(cx, |_, window, _| window.is_window_active())
                            .unwrap_or(false);
                        report(
                            "idle-window",
                            &[
                                ("index", index.to_string()),
                                ("secs", secs.to_string()),
                                ("switches", total.to_string()),
                                ("per_s", format!("{:.2}", total as f64 / secs as f64)),
                                ("active", active.to_string()),
                                ("paints", painted.to_string()),
                                ("top", top),
                            ],
                        );
                    }
                    report_mem(
                        "idle-done",
                        &[("missing_glyphs", missing.borrow().len().to_string())],
                    );
                    smaps_report("idle-done");
                    cx.update(|cx| cx.quit());
                }
                Mode::Thief => {
                    executor.timer(Duration::from_secs(secs)).await;
                    cx.update(|cx| cx.quit());
                }
                Mode::Bench => {
                    // Warm-up: the first second includes atlas fills and pipeline creation.
                    executor.timer(Duration::from_secs(1)).await;
                    let start_frames = window
                        .update(cx, |view, _, _| view.frames.borrow().paints.len())
                        .unwrap_or(0);
                    executor.timer(Duration::from_secs(secs)).await;
                    let _ = window.update(cx, |view, _, cx| {
                        let paints = &view.frames.borrow().paints[start_frames..];
                        let intervals: Vec<f64> = paints
                            .windows(2)
                            .map(|w| (w[1] - w[0]).as_secs_f64() * 1e3)
                            .collect();
                        let span = paints
                            .last()
                            .zip(paints.first())
                            .map_or(0.0, |(l, f)| (*l - *f).as_secs_f64());
                        report_mem(
                            "bench",
                            &[
                                ("frames", paints.len().to_string()),
                                ("mean_fps", format!("{:.1}", intervals.len() as f64 / span)),
                                ("p5_fps", format!("{:.1}", 1000.0 / percentile(&intervals, 95.0))),
                                ("p50_frame_ms", format!("{:.2}", percentile(&intervals, 50.0))),
                                ("p95_frame_ms", format!("{:.2}", percentile(&intervals, 95.0))),
                                ("max_frame_ms", format!("{:.2}", percentile(&intervals, 100.0))),
                                ("missing_glyphs", missing.borrow().len().to_string()),
                            ],
                        );
                        cx.quit();
                    });
                }
                Mode::Tray => tray(window, secs, main_start, executor, cx).await,
            }
        })
        .detach();
    });
}

/// B9 font fixture in a real window with the `assets/fonts/` set only (the platform text system
/// still has system fonts as a fallback, so `missing_glyphs` is only a floor here; the headless
/// test checks without system fonts).
fn run_fixture(app: gpui::Application) {
    app.run(|cx: &mut App| {
        let manifest = fixture::load_manifest();
        let missing = install_font_set(fixture::asset_fonts(&manifest), cx);
        let grid = fixture::load_grid(&manifest);
        let errors = fixture::check_manifest(&manifest, &grid);
        let [w, h] = manifest.grid.window_px;
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(w), px(h)), cx))),
            app_id: Some("zookeepr-s3-spike".into()),
            ..Default::default()
        };
        let open = cx.open_window(options, move |_, cx| cx.new(|_| FixtureView::new(&manifest, grid, Part::Both)));
        cx.spawn(async move |cx: &mut AsyncApp| {
            let Ok(window) = open.await else {
                eprintln!("open_window failed");
                std::process::exit(1);
            };
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = window.update(cx, |view, window, cx| {
                let m = *view.metrics.borrow();
                report(
                    "fixture",
                    &[
                        ("compositor", format!("{:?}", cx.compositor_name())),
                        ("adapter", format!("{:?}", selected_adapter().unwrap_or_default())),
                        ("scale", window.scale_factor().to_string()),
                        ("paints", view.paints.borrow().to_string()),
                        ("manifest_errors", errors.len().to_string()),
                        ("missing_glyphs", missing.borrow().len().to_string()),
                        ("advance_px", format!("{:.3}", m.advance)),
                        ("cell_dev_px", format!("{}x{}", m.cell_w_dev, m.line_h_dev)),
                        ("arrow_run_ligated", m.arrow_run_ligated.to_string()),
                    ],
                );
                for error in &errors {
                    eprintln!("S3 fixture manifest mismatch: {error}");
                }
                cx.quit();
            });
        })
        .detach();
    });
}

fn tray_report(phase: &str, events: &Rc<RefCell<u32>>, cx: &App) {
    report_mem(
        "tray",
        &[
            ("phase", phase.to_string()),
            ("gpu_fds", gpu_fds().to_string()),
            ("threads", thread_count().to_string()),
            ("windows", cx.windows().len().to_string()),
            ("windowed", cx.graphical_environment().is_some().to_string()),
            ("compositor", format!("{:?}", cx.compositor_name())),
            ("events", events.borrow().to_string()),
        ],
    );
}

/// Zero-window tray-only mode: close the window, switch to headless (drops the display connection
/// and its GPU context), take cross-thread "tray" events, report settled RSS, stay idle for
/// `idle_secs` (the runner samples wakeups), then reopen a window to prove the round trip.
async fn tray(
    window: WindowHandle<SpikeView>,
    idle_secs: u64,
    main_start: Instant,
    executor: BackgroundExecutor,
    cx: &mut AsyncApp,
) {
    let timer = |secs: u64| executor.timer(Duration::from_secs(secs));
    let events = Rc::new(RefCell::new(0u32));
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<u32>();
    {
        let events = events.clone();
        cx.spawn(async move |_| {
            while let Some(n) = rx.next().await {
                *events.borrow_mut() = n;
                report("tray-event", &[("n", n.to_string())]);
            }
        })
        .detach();
    }
    timer(3).await;
    cx.update(|cx| tray_report("windowed", &events, cx));
    let _ = window.update(cx, |_, window, _| window.remove_window());
    timer(1).await;
    cx.update(|cx| tray_report("window-closed", &events, cx));
    let switch = cx.update(|cx| cx.request_windowing(WindowingRequest::Headless));
    if let Err(error) = switch.await {
        report("tray", &[("phase", "headless-switch-failed".into()), ("error", format!("{error:?}"))]);
    }
    // Simulated tray/IPC events from a real OS thread (as D-Bus SNI or connection threads would
    // deliver them): 3 events 1 s apart, then silence.
    std::thread::spawn(move || {
        for n in 1..=3 {
            std::thread::sleep(Duration::from_secs(1));
            let _ = tx.unbounded_send(n);
        }
    });
    timer(12).await;
    cx.update(|cx| tray_report("headless-settled", &events, cx));
    smaps_report("tray-settled");
    malloc_trim();
    cx.update(|cx| tray_report("headless-trimmed", &events, cx));
    smaps_report("tray-trimmed");
    let before = thread_switches();
    timer(idle_secs).await;
    let (total, top) = switch_delta(&before, &thread_switches());
    report(
        "tray-idle",
        &[
            ("secs", idle_secs.to_string()),
            ("switches", total.to_string()),
            ("per_s", format!("{:.2}", total as f64 / idle_secs as f64)),
            ("top", top),
        ],
    );
    let reopen = cx.update(|cx| {
        cx.request_windowing(WindowingRequest::Windowed(GraphicalEnvironment::detect()))
    });
    match reopen.await {
        Ok(()) => {
            let open = cx.update(|cx| open_spike_window(Mode::Tray, main_start, cx));
            let opened = open.await.is_ok();
            timer(3).await;
            cx.update(|cx| {
                report("tray", &[("phase", "reopened".into()), ("ok", opened.to_string())]);
                tray_report("reopened", &events, cx);
            });
        }
        Err(error) => {
            report("tray", &[("phase", "reopen-failed".into()), ("error", format!("{error:?}"))])
        }
    }
    cx.update(|cx| cx.quit());
}
