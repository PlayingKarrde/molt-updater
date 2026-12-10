//! U2 reference screen. Static data only; see ui/reference.slint.
//!
//! Environment:
//! - `MOLT_REF_SCHEME=light|dark` forces a scheme (default: follow the OS).
//! - `MOLT_REF_REDUCED_MOTION=1` sets `Theme.reduced-motion`.
//! - `MOLT_REF_SNAPSHOT=out.png` renders the window to a PNG and exits. This uses
//!   Slint's own renderer (`Window::take_snapshot`), so it never captures other windows.

use std::{fs::File, io::BufWriter, time::Duration};

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    let ui = MainWindow::new()?;
    let theme = ui.global::<Theme>();
    match std::env::var("MOLT_REF_SCHEME").as_deref() {
        Ok("light") => theme.set_mode(ThemeMode::Light),
        Ok("dark") => theme.set_mode(ThemeMode::Dark),
        _ => {}
    }
    if std::env::var_os("MOLT_REF_REDUCED_MOTION").is_some() {
        theme.set_reduced_motion(true);
    }
    let snapshot = std::env::var_os("MOLT_REF_SNAPSHOT");
    if snapshot.is_some() {
        // Freeze the spinners so the capture is repeatable.
        ui.global::<Ref>().set_animate(false);
    }
    let weak = ui.as_weak();
    let timer = slint::Timer::default();
    if let Some(path) = snapshot {
        timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(1500),
            move || {
                let ui = weak.unwrap();
                match ui.window().take_snapshot() {
                    Ok(buf) => {
                        if let Err(e) = write_png(&path, &buf) {
                            eprintln!("could not write snapshot: {e}");
                        }
                    }
                    Err(e) => eprintln!("snapshot failed: {e}"),
                }
                let _ = slint::quit_event_loop();
            },
        );
    }
    ui.run()
}

fn write_png(
    path: &std::ffi::OsStr,
    buf: &slint::SharedPixelBuffer<slint::Rgba8Pixel>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut encoder = png::Encoder::new(
        BufWriter::new(File::create(path)?),
        buf.width(),
        buf.height(),
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(buf.as_bytes())?;
    Ok(())
}
