//! What goes into the Activity log: only what tells the user something, so that the 500
//! entries it keeps last.

mod common;

use common::{Env, key, linux, portable, release};
use molt_core::activity::{ActivityEntry, ActivityKind};
use molt_core::config::Config;
use molt_core::outcome::Outcome;
use molt_core::status::Operation;
use molt_core::{AppType, MoltError};
use molt_engine::command::Selection;
use molt_engine::{Ack, Command, Query, Reply};

fn env() -> Env {
    let env = Env::new(linux());
    let mut apps = Vec::new();
    for name in ["new", "gone"] {
        apps.push(portable(name, &env.apps_dir().join(name)));
    }
    env.releases
        .set("new", release("v2.0.0", &["new-linux-x86_64.tar.gz"]));
    env.releases.fail("gone", MoltError::RepoMissing);
    env.store()
        .save_config(&Config {
            apps,
            ..Config::default()
        })
        .unwrap();
    env
}

async fn log(e: &common::Engine) -> Vec<ActivityEntry> {
    let query = Query::Activity {
        app: None,
        limit: 0,
    };
    match e.handle.query(query).await.unwrap() {
        Reply::Activity(entries) => entries,
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_check_of_several_apps_is_one_entry_and_clearing_can_be_undone() {
    let env = env();
    let mut e = env.start();
    e.ready().await;
    e.check(Selection::All).await;
    let entries = log(&e).await;
    let [entry] = entries.as_slice() else {
        panic!("{entries:?}");
    };
    let ActivityKind::Batch {
        operation: Operation::Check,
        counts,
        results,
    } = &entry.kind
    else {
        panic!("{entry:?}");
    };
    assert_eq!((counts.available, counts.failed), (1, 1));
    assert_eq!(results.len(), 2);
    assert!(entry.kind.mentions(&key("gone", AppType::Portable)));

    // One app on its own gets its own entry.
    let gone = vec![key("gone", AppType::Portable)];
    e.check(Selection::Apps(gone)).await;
    let before = log(&e).await;
    assert_eq!(before.len(), 2);
    assert!(matches!(
        &before[0].kind,
        ActivityKind::Job { result, .. } if matches!(result.outcome, Outcome::Failed { .. })
    ));

    let Ok(Ack::Undoable { undo }) = e.send(Command::ClearActivity).await else {
        panic!("not undoable");
    };
    assert_eq!(log(&e).await, []);
    e.send(Command::Undo { expect: Some(undo) }).await.unwrap();
    assert_eq!(log(&e).await, before);
    e.stop().await;
}
