//! The real program: what its start prints never holds the user information, the query or the
//! fragment of an address, whether the start succeeds or ends with a configuration error.

use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const MARKER: &str = "SECRETMARKER7391";

/// Held by every test whose program binds port 8080, so two of them never run at once.
static LISTENING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn listening() -> std::sync::MutexGuard<'static, ()> {
    LISTENING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn program(environment: &[(&str, &str)]) -> Child {
    let mut command = Command::new(env!("CARGO_BIN_EXE_meiertobler-ui"));
    command.env_clear().stdout(Stdio::piped()).stderr(Stdio::piped());
    for (name, value) in environment {
        command.env(name, value);
    }
    command.spawn().expect("the program starts")
}

/// The longest a started program may take to end with a configuration error, or to print its start
/// lines: a refusal comes within a second; the margin is for a loaded machine. A program that is
/// still running after it, for example one that accepted an address it must refuse, fails the test.
const LIMIT: Duration = Duration::from_secs(30);

/// The program ends with a configuration error: its exit code and everything it printed.
fn refused(environment: &[(&str, &str)]) -> (Option<i32>, String) {
    let mut child = program(environment);
    let readers: Vec<_> = [
        Box::new(child.stdout.take().expect("stdout")) as Box<dyn std::io::Read + Send>,
        Box::new(child.stderr.take().expect("stderr")),
    ]
    .into_iter()
    .map(|mut stream| {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stream.read_to_string(&mut text);
            text
        })
    })
    .collect();
    let started = Instant::now();
    let code = loop {
        if let Some(status) = child.try_wait().expect("the program can be asked") {
            break status.code();
        }
        if started.elapsed() > LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            let printed: String = readers.into_iter().map(|r| r.join().unwrap_or_default()).collect();
            panic!("the program did not end within {LIMIT:?}; it printed: {printed}");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let printed: String = readers.into_iter().map(|r| r.join().unwrap_or_default()).collect();
    (code, printed)
}

#[test]
fn a_refused_address_is_named_by_its_setting_and_its_value_is_not_printed() {
    let mut offenders = Vec::new();
    for (name, value) in [
        ("SMARTGUARD_URL", format!("ftp://user:{MARKER}@x/?q={MARKER}#{MARKER}")),
        ("SMARTGUARD_URL", format!("{MARKER}-no-address")),
        ("PUBLIC_URL", format!("http://user:{MARKER}@host/path?q={MARKER}#{MARKER}")),
        ("PUBLIC_URL", format!("{MARKER}-no-address")),
    ] {
        let (code, printed) = refused(&[(name, value.as_str())]);
        assert_eq!(code, Some(2), "{name}: {printed}");
        assert!(printed.contains(name), "{printed}");
        if printed.contains(MARKER) {
            offenders.push(format!("{name} printed its value: {printed}"));
        }
    }
    assert!(offenders.is_empty(), "{}", offenders.join("\n"));
}

#[test]
fn an_invalid_metrics_port_or_an_unusable_token_file_stops_the_start() {
    let directory = std::env::temp_dir().join(format!("meiertobler-ui-start-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let spaced = directory.join("spaced");
    std::fs::write(&spaced, format!("{MARKER} token\n")).unwrap();
    let missing = directory.join("missing");
    for (environment, setting) in [
        (vec![("METRICS_PORT", "8080")], "METRICS_PORT"),
        (vec![("METRICS_PORT", "0")], "METRICS_PORT"),
        (vec![("METRICS_PORT", "8619"), ("METRICS_TOKEN_FILE", missing.to_str().unwrap())], "METRICS_TOKEN_FILE"),
        (vec![("METRICS_PORT", "8619"), ("METRICS_TOKEN_FILE", directory.to_str().unwrap())], "METRICS_TOKEN_FILE"),
        (vec![("METRICS_PORT", "8619"), ("METRICS_TOKEN_FILE", spaced.to_str().unwrap())], "METRICS_TOKEN_FILE"),
    ] {
        let (code, printed) = refused(&environment);
        assert_eq!(code, Some(2), "{environment:?}: {printed}");
        assert!(printed.contains(setting), "{environment:?}: {printed}");
        assert!(!printed.contains(MARKER), "the token never reaches the log: {printed}");
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// Sends one HTTP/1.1 request to the port and returns the whole answer; waits up to `LIMIT` for the port to listen.
fn request(port: u16, authorization: &str) -> String {
    use std::io::Write;
    let started = Instant::now();
    loop {
        match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Ok(mut stream) => {
                write!(stream, "GET /metrics HTTP/1.1\r\nHost: metrics\r\n{authorization}Connection: close\r\n\r\n").unwrap();
                let mut answer = String::new();
                stream.read_to_string(&mut answer).unwrap();
                return answer;
            }
            Err(error) if started.elapsed() > LIMIT => panic!("port {port} does not listen within {LIMIT:?}: {error}"),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

#[test]
fn the_metrics_listen_on_their_own_port_with_the_token() {
    let _port_8080 = listening();
    let directory = std::env::temp_dir().join(format!("meiertobler-ui-listen-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let token = directory.join("token");
    std::fs::write(&token, format!("{MARKER}\n")).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    let mut child = program(&[("SMARTGUARD_URL", "http://127.0.0.1:1"), ("METRICS_PORT", port.as_str()), ("METRICS_TOKEN_FILE", token.to_str().unwrap())]);
    let port: u16 = port.parse().unwrap();
    let refused = request(port, "");
    let granted = request(port, &format!("Authorization: Bearer {MARKER}\r\n"));
    let _ = child.kill();
    let _ = child.wait();
    std::fs::remove_dir_all(&directory).unwrap();
    assert!(refused.starts_with("HTTP/1.1 401"), "{refused}");
    assert!(granted.starts_with("HTTP/1.1 200"), "{granted}");
    assert!(granted.to_ascii_lowercase().contains("content-type: text/plain; version=0.0.4; charset=utf-8"), "{granted}");
    assert!(granted.contains("meiertobler_recorder_login_usable 0"), "without a database the recorder has no login: {granted}");
}

#[test]
fn a_started_service_prints_its_addresses_without_user_information_query_or_fragment() {
    let _port_8080 = listening();
    let mut child = program(&[
        ("SMARTGUARD_URL", format!("http://user:{MARKER}@127.0.0.1:1/api?q={MARKER}#{MARKER}").as_str()),
        ("PUBLIC_URL", format!("http://user:{MARKER}@swarm-01?q={MARKER}#{MARKER}").as_str()),
    ]);
    let (sender, receiver) = mpsc::channel();
    for stream in [Box::new(child.stdout.take().expect("stdout")) as Box<dyn std::io::Read + Send>, Box::new(child.stderr.take().expect("stderr"))] {
        let sender = sender.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                let _ = sender.send(line);
            }
        });
    }
    drop(sender);
    let mut printed = String::new();
    // the line that names the addresses is the first of the start; the history line follows it, all within the limit
    let started = Instant::now();
    while let Some(remaining) = LIMIT.checked_sub(started.elapsed()) {
        let Ok(line) = receiver.recv_timeout(remaining) else { break };
        printed.push_str(&line);
        printed.push('\n');
        if line.contains("the history is") {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(printed.contains("the service listens on"), "the start line is missing: {printed}");
    assert!(printed.contains("http://127.0.0.1:1/api"), "{printed}");
    assert!(printed.contains("http://swarm-01"), "{printed}");
    assert!(!printed.contains(MARKER), "an address printed its user information, query or fragment: {printed}");
}
