// SPDX-License-Identifier: AGPL-3.0-or-later
//! `birdokulo serve` loads its data again on SIGHUP (docs/operation.md): the new files are served once loaded, a file
//! that cannot be read leaves the old data in place.
#![cfg(unix)]

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/musterstadt.csv");

fn birdokulo() -> Command {
    Command::new(env!("CARGO_BIN_EXE_birdokulo"))
}

fn index(data: &Path, out: &Path, date: &str) {
    let status = birdokulo()
        .args(["index", "--data"])
        .arg(data)
        .arg("--out")
        .arg(out)
        .args(["--date", date])
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}

/// The body of a GET, over a plain connection.
fn get(address: &str, path: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n").unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer.split_once("\r\n\r\n").map(|(_, body)| body.to_owned()).unwrap_or_default()
}

fn hangup(pid: u32) {
    assert!(Command::new("kill").args(["-HUP", &pid.to_string()]).status().unwrap().success());
}

/// Waits until the data says `wanted`, or fails after ten seconds.
fn until(address: &str, wanted: &str) {
    let started = Instant::now();
    while !get(address, "/api/v1/data").contains(wanted) {
        assert!(started.elapsed() < Duration::from_secs(10), "never: {wanted}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn sighup_loads_the_data_again() {
    let dir = std::env::temp_dir().join(format!("birdokulo-sighup-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let served = dir.join("served.birdokulo");
    index(Path::new(FIXTURE), &served, "osm=2026-12-01");
    let mut server = birdokulo()
        .args(["serve", "--no-web", "--port", "0", "--data"])
        .arg(&served)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    BufReader::new(server.stdout.take().unwrap()).read_line(&mut ready).unwrap();
    let address = ready.split("http://").nth(1).unwrap().split_whitespace().next().unwrap().to_owned();
    assert!(get(&address, "/api/v1/data").contains("2026-12-01"));
    // New data under the same name, moved over the old file.
    index(Path::new(FIXTURE), &dir.join("new.birdokulo"), "osm=2026-12-02");
    std::fs::rename(dir.join("new.birdokulo"), &served).unwrap();
    hangup(server.id());
    until(&address, "2026-12-02");
    // A damaged file, moved over the old one: the old data stays – its houses too, read from the file still open –
    // and stderr says why.
    std::fs::write(dir.join("damaged.birdokulo"), b"not an index").unwrap();
    std::fs::rename(dir.join("damaged.birdokulo"), &served).unwrap();
    hangup(server.id());
    std::thread::sleep(Duration::from_millis(500));
    assert!(get(&address, "/api/v1/data").contains("2026-12-02"));
    assert!(get(&address, "/api/v1/search?q=Musterstadt").contains("Musterstadt"));
    assert!(
        get(&address, "/api/v1/search?q=Musterstra%C3%9Fe%207%2C%20Musterstadt").contains(r#""housenumbers":["7"]"#)
    );
    server.kill().unwrap();
    let mut errors = String::new();
    server.stderr.take().unwrap().read_to_string(&mut errors).unwrap();
    assert!(errors.contains("birdokulo: reloaded"), "{errors}");
    assert!(errors.contains("reload failed, the old data stays"), "{errors}");
    let _ = server.wait();
    let _ = std::fs::remove_dir_all(&dir);
}
