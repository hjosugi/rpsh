//! Test-Connection against a listener this test owns, on the loopback address.

use std::net::TcpListener;
use std::process::Command;

#[test]
fn tcp_port_reports_whether_a_listener_answers() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let script = format!("Test-Connection '127.0.0.1' -TcpPort {port} -TimeoutSeconds 5");
    let output = Command::new(env!("CARGO_BIN_EXE_rpsh"))
        .args(["-NoProfile", "-Command", &script])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "True");
    assert!(output.status.success());
}
