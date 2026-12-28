//! Runs the window around an engine: the event pump, the clock, and the way out.

use std::time::Duration;

use molt_core::MoltError;
use molt_engine::{EngineHandle, Event, EventStream, Query, Reply};
use molt_store::MoltPaths;
use slint::ComponentHandle;

use crate::app::{self, Message};
use crate::ui::MainWindow;

/// Show the window and run until the engine has stopped. `start` spawns the engine; it is
/// called inside the runtime.
pub fn run(
    start: impl FnOnce() -> Result<(EngineHandle, EventStream, MoltPaths), MoltError>,
) -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let window = MainWindow::new()?;
    let (engine, events, paths) = {
        let _inside = runtime.enter();
        start()?
    };
    app::install(&window, engine.clone(), runtime.handle().clone(), paths);
    runtime.spawn(pump(engine, events));
    let clock = slint::Timer::default();
    clock.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(1),
        app::tick,
    );
    window.show()?;
    // Ends when the engine has stopped (`app::App::event`), not when the window closes.
    slint::run_event_loop_until_quit()?;
    app::save_view();
    runtime.shutdown_timeout(Duration::from_secs(2));
    Ok(())
}

/// Hand events to the window in order, everything that has arrived at once.
async fn pump(engine: EngineHandle, mut events: EventStream) {
    loop {
        let mut batch = Vec::new();
        let mut next = events.recv().await;
        let gone = next.is_none();
        while let Some(event) = next {
            // The window starts from a snapshot; the events after it keep it current.
            if matches!(event, Event::Ready)
                && let Ok(Reply::Snapshot(s)) = engine.query(Query::Snapshot).await
            {
                batch.push(Message::Snapshot(s));
            }
            batch.push(Message::Event(Box::new(event)));
            next = events.try_recv();
        }
        if gone {
            batch.push(Message::Gone);
        }
        if slint::invoke_from_event_loop(move || app::receive(batch)).is_err() || gone {
            return;
        }
        // At most about 30 redraws a second, however busy the engine is.
        tokio::time::sleep(Duration::from_millis(33)).await;
    }
}
