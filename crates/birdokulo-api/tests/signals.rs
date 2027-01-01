// SPDX-License-Identifier: AGPL-3.0-or-later
//! Whoever is told that the server is ready may signal it at once: SIGTERM ends it in order, SIGHUP does not end it.
//! A signal nobody listens for yet ends the process, and so this test. It is alone in its file, and so in its process: once
//! a test has listened for a signal, its process no longer ends by it.
#![cfg(unix)]

use std::{path::Path, process::Command, time::Duration};

use birdokulo_service::Workspace;

#[test]
fn signals_count_from_the_moment_the_server_is_ready() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/musterstadt.csv");
    let workspace = Workspace::load(&[data]).unwrap();
    let signal = |name: &str| {
        let sent = Command::new("kill").args([name, &std::process::id().to_string()]).status().unwrap();
        assert!(sent.success());
    };
    let ready = |_| {
        signal("-TERM");
        signal("-HUP");
    };
    let address = ([127, 0, 0, 1], 0).into();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime
        .block_on(async {
            tokio::time::timeout(Duration::from_secs(60), birdokulo_api::serve(workspace, address, false, ready)).await
        })
        .expect("SIGTERM ends the server")
        .unwrap();
}
