//! The window on made-up apps: `cargo run -p molt-updater --example demo`.
//!
//! Every row state can be seen and every button pressed without the network, real apps or
//! the user's config. The releases and the platform are the engine tests' fakes; the files
//! live in a temporary folder that goes when the demo is quit.

#[path = "../src/app.rs"]
mod app;
#[path = "../../../crates/molt-engine/tests/common/mod.rs"]
mod common;
#[path = "../src/markdown.rs"]
mod markdown;
#[path = "../src/model.rs"]
mod model;
#[path = "../src/shell.rs"]
mod shell;
#[path = "../src/text.rs"]
mod text;
#[allow(unsafe_code, missing_debug_implementations, clippy::all)]
mod ui {
    slint::include_modules!();
}

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{installer, key, portable, record, release, windows, zip_bytes};
use molt_core::config::{Category, Config};
use molt_core::state::{InstalledRecord, StateFile};
use molt_core::{AppType, MoltError, Timestamp};
use molt_engine::{Clock, SystemClock};

const NOTES: &str = "## What's new\n\n- Faster **startup**, and a [new site](https://example.test).\n- Fixed a crash when a file was missing.\n\n> Back up your settings first.\n\n```\nacme --migrate\n```\n";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let env = common::Env::new(windows());
    let now = SystemClock.now();
    env.clock.0.store(now.0, Ordering::SeqCst);
    env.releases.0.chunks.store(120, Ordering::SeqCst);
    *env.releases.0.chunk_delay.lock().unwrap() = Duration::from_millis(60);
    *env.platform.0.run_delay.lock().unwrap() = Duration::from_secs(8);

    let apps = env.apps_dir();
    let mut config = Config {
        portable_root: Some(apps.to_string_lossy().into_owned()),
        categories: ["Games", "Tools"]
            .map(|name| Category {
                name: name.into(),
                dir: apps.join(name).to_string_lossy().into_owned(),
                extra: Default::default(),
            })
            .into(),
        ..Config::default()
    };
    let mut state = StateFile::default();

    // (name, category, installed version)
    let mut portables = vec![
        ("Lantern", "Games", Some("1.4.0")),
        ("Tidepool", "Games", Some("0.9.2")),
        ("Harbor", "Games", None),
        ("Quill", "Tools", Some("3.1.0")),
        ("Sprocket", "Tools", Some("2.0.0")),
        ("Ghostly", "Tools", Some("1.0.0")),
        ("Puzzle", "Tools", Some("5.0.0")),
        ("Broken", "", Some("1.1.0")),
    ];
    let filler: Vec<String> = (1..=40).map(|n| format!("App-{n:02}")).collect();
    portables.extend(filler.iter().map(|n| (n.as_str(), "", Some("2.0.0"))));
    for (name, category, installed) in portables {
        // Where Molt itself would put it: no folder of its own.
        let dir = apps.join(category).join(name);
        let mut def = portable(name, &dir);
        def.dir = None;
        def.category = (!category.is_empty()).then(|| category.into());
        config.apps.push(def);
        if let Some(version) = installed {
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join(format!("{name}.exe")), "old")?;
            state.apps.insert(
                key(name, AppType::Portable),
                InstalledRecord {
                    tag: format!("v{version}"),
                    version: version.into(),
                    asset_name: None,
                    installed_at: None,
                    files: vec![format!("{name}.exe")],
                    extra: Default::default(),
                },
            );
        }
        let file = format!("{name}-win-x64.zip");
        let mut r = release("v2.0.0", &[&file]);
        r.published_at = Some(Timestamp(now.0 - 3 * name.len() as i64 * 86_400_000));
        r.notes = Some(NOTES.into());
        env.releases.set(name, r);
        env.releases.file(
            &file,
            zip_bytes(&[(&format!("{name}.exe"), &"new version ".repeat(9000))]),
        );
    }
    // The odd ones out.
    env.releases.fail("Ghostly", MoltError::RepoMissing);
    env.releases.set(
        "Puzzle",
        release("v6.0.0", &["Puzzle-source.tar.xz", "Puzzle-extra.bin"]),
    );
    env.releases
        .file("Broken-win-x64.zip", b"not a zip".to_vec());

    for (name, installed) in [("Beacon", Some("1.0.0")), ("Compass", None)] {
        config.apps.push(installer(name));
        let file = format!("{name}-win-x64.msi");
        let mut r = release("v2.0.0", &[&file]);
        r.notes = Some(NOTES.into());
        env.releases.set(name, r);
        env.releases.file(&file, vec![7; 200_000]);
        env.platform
            .0
            .installs
            .lock()
            .unwrap()
            .insert(name.into(), record(name, "2.0.0"));
        if let Some(v) = installed {
            env.platform
                .0
                .inventory
                .lock()
                .unwrap()
                .push(record(name, v));
        }
    }
    // A second folder, to try changing the portable apps folder.
    std::fs::create_dir_all(env.dir.path().join("apps/New folder"))?;
    env.store().save_config(&config)?;
    env.store().save_state(&state)?;

    // To try how the window comes back: MOLT_DEMO_WINDOW names a file that outlives the demo.
    let window = env.paths.window_state_file();
    let kept = std::env::var_os("MOLT_DEMO_WINDOW");
    if let Some(kept) = &kept {
        let _ = std::fs::copy(kept, &window);
    }
    shell::run(|| {
        let engine = env.start();
        Ok((engine.handle, engine.events, env.paths.clone()))
    })?;
    if let Some(kept) = &kept {
        std::fs::copy(&window, kept)?;
    }
    Ok(())
}
