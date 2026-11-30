//! The command names, environment rules, and text of the last Go release.

use axum::{
    Router,
    body::Bytes,
    routing::{get, post},
};
use cli_command_kit::Mode;
use einstar_vega::{CancellationToken, Value};
use einstar_vega_cli::{Error, Result, cli, mock, output};
use std::process::{Command, Output, Stdio};

struct Server {
    port: String,
    cancel: CancellationToken,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
}

impl Server {
    async fn mock() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port().to_string();
        let cancel = CancellationToken::new();
        let task = tokio::spawn(mock::serve(listener, cancel.clone()));
        Self { port, cancel, task }
    }

    async fn routes(router: Router) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port().to_string();
        let cancel = CancellationToken::new();
        let shutdown = cancel.clone();
        let task = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(shutdown.cancelled_owned())
                .await
        });
        Self { port, cancel, task }
    }

    async fn run(&self, mode: Mode, args: &[&str]) -> (Result<()>, String) {
        let mut bytes = Vec::new();
        let prefix = ["vega-cli", "--ip", "127.0.0.1", "--port", &self.port];
        let result = cli::execute(
            prefix.iter().chain(args),
            mode,
            &CancellationToken::new(),
            &mut bytes,
        )
        .await;
        (result, String::from_utf8(bytes).unwrap())
    }

    async fn stop(self) {
        self.cancel.cancel();
        self.task.await.unwrap().unwrap();
    }
}

fn temporary() -> tempfile::TempDir {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".tmp");
    std::fs::create_dir_all(&root).unwrap();
    tempfile::tempdir_in(root).unwrap()
}

fn cbor(value: serde_json::Value) -> Vec<u8> {
    cbor4ii::serde::to_vec(Vec::new(), &value).unwrap()
}

fn process() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vega-cli"));
    for key in ["VEGA_IP", "VEGA_PORT", "VEGA_OUTPUT", "AGENT"] {
        command.env_remove(key);
    }
    command.stdin(Stdio::null());
    command
}

async fn output(mut command: Command) -> Output {
    tokio::task::spawn_blocking(move || command.output().unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn human_listings_match_go_and_both_command_spellings_agree() {
    let server = Server::mock().await;
    let projects = "NAME       PATH                   DATE TIME\n\
                    Project1   /mnt/sdcard/Project1   2023-10-27T10:00:00Z\n\
                    Project2   /mnt/sdcard/Project2   2023-10-28T11:00:00Z\n";
    let info = "Connecting to Einstar Vega scanner...\n\
                \n--- Device Information ---\n\
                batteryLevel:      85\n\
                firmwareVersion:   1.3.0-22\n\
                model:             Vega\n\
                ssdPath:           /mnt/sdcard\n";
    for args in [&["projects"][..], &["project", "list"]] {
        let (result, text) = server.run(Mode::Human, args).await;
        result.unwrap();
        assert_eq!(text, projects, "{args:?}");
    }
    for args in [&["info"][..], &["device", "inspect"]] {
        let (result, text) = server.run(Mode::Human, args).await;
        result.unwrap();
        assert_eq!(text, info, "{args:?}");
    }
    server.stop().await;
}

#[tokio::test]
async fn human_download_text_matches_go_and_files_are_readable_by_others() {
    let server = Server::mock().await;
    for args in [&["download"][..], &["project", "download"]] {
        let root = temporary();
        let path = root.path().to_str().unwrap();
        let mut args = args.to_vec();
        args.extend(["Project1", "-o", path]);
        let (result, text) = server.run(Mode::Human, &args).await;
        result.unwrap();
        assert_eq!(
            text,
            "Connecting to Einstar Vega scanner...\n\
             Successfully connected to scanner.\n\
             \nScanning project \"Project1\" (/mnt/sdcard/Project1)...\n\
             Found 3 files in project \"Project1\". Starting download...\n\
             [1/3] mesh.beb (0.00 MB)...\n  100% (1024/1024 bytes)\n  Done.\n\
             [2/3] preview.png (0.00 MB)...\n  100% (1024/1024 bytes)\n  Done.\n\
             [3/3] frame0/DepthImg_0.dat (0.00 MB)...\n  100% (1024/1024 bytes)\n  Done.\n\
             \nAll downloads complete.\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let plain = root.path().join("plain");
            std::fs::write(&plain, "").unwrap();
            let mode = |path| std::fs::metadata(path).unwrap().permissions().mode();
            assert_eq!(mode(root.path().join("Project1/mesh.beb")), mode(plain));
        }
    }
    server.stop().await;
}

#[tokio::test]
async fn selection_is_required_by_the_short_download_command() {
    let server = Server::mock().await;
    let (result, text) = server.run(Mode::Human, &["download"]).await;
    assert_eq!(cli::exit_status(&result.unwrap_err()), 64);
    assert!(text.is_empty());
    server.stop().await;
}

#[tokio::test]
async fn an_empty_device_reports_no_projects() {
    let router = Router::new().route(
        "/request/projectsInfo",
        get(|| async { cbor(serde_json::json!({"result":{}})) }),
    );
    let server = Server::routes(router).await;
    let (result, text) = server.run(Mode::Human, &["projects"]).await;
    result.unwrap();
    assert_eq!(text, "No projects found on the device.\n");
    let (result, text) = server.run(Mode::Agent, &["projects"]).await;
    result.unwrap();
    assert_eq!(text, "NAME\tPATH\tDATE TIME\n");
    server.stop().await;
}

fn unlistable(names: &'static [&'static str]) -> Router {
    Router::new()
        .route("/connect", get(|| async { "connect success" }))
        .route(
            "/request/projectsInfo",
            get(move || async move {
                let projects: serde_json::Map<_, _> = names
                    .iter()
                    .map(|name| {
                        let path = format!("/{name}");
                        let info = serde_json::json!({"Path":path,"DateTime":"today"});
                        (name.to_string(), info)
                    })
                    .collect();
                cbor(serde_json::json!({"result":projects}))
            }),
        )
        .route(
            "/request/listFilePaths",
            post(|body: Bytes| async move {
                let request: serde_json::Value = cbor4ii::serde::from_slice(&body).unwrap();
                if request["path"] == "/Broken" {
                    vec![0xff]
                } else {
                    cbor(serde_json::json!({"result":[0,["/Good/a"]]}))
                }
            }),
        )
        .route(
            "/file/info",
            post(|| async { 100_000_u64.to_be_bytes().to_vec() }),
        )
        .route("/file/content", post(|| async { vec![7; 100_000] }))
}

#[tokio::test]
async fn one_unlistable_project_does_not_stop_the_others() {
    let server = Server::routes(unlistable(&["Broken", "Good"])).await;
    for mode in [Mode::Human, Mode::Agent] {
        let root = temporary();
        let path = root.path().to_str().unwrap();
        let (result, text) = server.run(mode, &["download", "--all", "-o", path]).await;
        let error = result.unwrap_err();
        assert_eq!(cli::exit_status(&error), 6);
        assert!(matches!(error, Error::Partial { completed: 1, .. }));
        assert!(error.to_string().contains("listing Broken"), "{error}");
        let expected = match mode {
            Mode::Human => "Error listing files for Broken: ",
            Mode::Agent => "failed:Broken:",
        };
        assert!(text.contains(expected), "{text}");
        assert_eq!(
            std::fs::read(root.path().join("Good/a")).unwrap().len(),
            100_000
        );
        // Progress is reported per tenth of a file, not per received chunk.
        let steps = text.lines().filter(|line| line.contains("/100000")).count();
        assert!((1..=11).contains(&steps), "{text}");
    }
    server.stop().await;
    let server = Server::routes(unlistable(&["Broken"])).await;
    let root = temporary();
    let path = root.path().to_str().unwrap();
    let (result, _) = server
        .run(Mode::Human, &["download", "Broken", "-o", path])
        .await;
    assert_eq!(cli::exit_status(&result.unwrap_err()), 1);
    server.stop().await;
}

#[test]
fn byte_progress_repeats_only_when_a_tenth_completes() {
    use einstar_vega::Progress;
    use einstar_vega_cli::{output::DownloadReport, workflow::DownloadEvent};
    let path = std::path::PathBuf::from("out/P/a");
    for (mode, expected) in [
        (Mode::Human, 11),
        // One line per step and no file heading.
        (Mode::Agent, 10),
    ] {
        let mut report = DownloadReport::new(mode, std::path::Path::new("out"));
        let mut text = Vec::new();
        let started = DownloadEvent::Started {
            path: path.clone(),
            index: 1,
            total: 1,
            size: 1000,
        };
        report.write(&mut text, started).unwrap();
        for downloaded in (100..=1000).step_by(1) {
            let progress = Progress {
                downloaded,
                total: 1000,
            };
            let path = path.clone();
            report
                .write(&mut text, DownloadEvent::Progress { path, progress })
                .unwrap();
        }
        let text = String::from_utf8(text).unwrap();
        assert_eq!(text.lines().count(), expected, "{text}");
        let progress = Progress {
            downloaded: 0,
            total: 0,
        };
        let path = path.clone();
        let mut report = DownloadReport::new(mode, std::path::Path::new("out"));
        let mut text = Vec::new();
        report
            .write(&mut text, DownloadEvent::Progress { path, progress })
            .unwrap();
        assert_eq!(text.is_empty(), mode == Mode::Human);
    }
}

#[tokio::test]
async fn empty_environment_variables_count_as_unset() {
    let server = Server::mock().await;
    let root = temporary();
    let mut command = process();
    command
        .current_dir(root.path())
        .env("VEGA_IP", "127.0.0.1")
        .env("VEGA_OUTPUT", "")
        .args(["download", "Project1", "--port", &server.port]);
    let result = output(command).await;
    assert!(result.status.success(), "{result:?}");
    assert!(root.path().join("projects/Project1/mesh.beb").exists());

    let mut command = process();
    command
        .current_dir(root.path())
        .args(["download", "Project2", "-o", "", "--ip", "127.0.0.1"])
        .env("VEGA_PORT", &server.port);
    let result = output(command).await;
    assert!(result.status.success(), "{result:?}");
    assert!(root.path().join("Project2/mesh.beb").exists());

    let mut command = process();
    command.env("VEGA_IP", "").env("VEGA_PORT", "").arg("info");
    let result = output(command).await;
    assert_eq!(result.status.code(), Some(64));
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert!(
        stderr.contains("--ip is required (or set VEGA_IP environment variable)"),
        "{stderr}"
    );
    server.stop().await;
}

#[test]
fn bare_mock_command_serves_and_version_keeps_its_go_shorthand() {
    use std::io::{BufRead, BufReader};
    let reservation = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = reservation.local_addr().unwrap().port();
    drop(reservation);
    let mut child = process()
        .args(["mock", "--port", &port.to_string()])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    let read = BufReader::new(child.stdout.take().unwrap()).read_line(&mut line);
    child.kill().unwrap();
    child.wait().unwrap();
    read.unwrap();
    assert_eq!(line, format!("Mock Vega server listening on :{port}...\n"));
    for flag in ["-v", "-V", "--version"] {
        let version = process().arg(flag).output().unwrap();
        assert!(version.status.success());
        assert_eq!(
            version.stdout,
            concat!(env!("CARGO_PKG_VERSION"), "\n").as_bytes()
        );
    }
}

#[test]
fn metadata_values_and_sizes_use_go_notation() {
    let text = |value: &str| Value::Text(value.into());
    for (value, expected) in [
        (Value::Float(0.85), "0.85"),
        (Value::Float(21.0), "21"),
        (Value::Float(0.0), "0"),
        (Value::Float(1e-7), "1e-07"),
        (Value::Float(2.5e21), "2.5e+21"),
        (Value::Float(f64::INFINITY), "+Inf"),
        (Value::Float(f64::NEG_INFINITY), "-Inf"),
        (Value::Float(f64::NAN), "NaN"),
        (Value::Null, "<nil>"),
        (Value::Bytes(vec![0, 255]), "[0 255]"),
        (Value::Array(vec![Value::Integer(1), text("b")]), "[1 b]"),
        (
            Value::Map(vec![(text("b"), Value::Bool(true)), (text("a"), text("x"))]),
            "map[a:x b:true]",
        ),
        (Value::Tag(0, Box::new(text("date"))), "date"),
        (Value::Tag(24, Box::new(text("x"))), "{24 x}"),
    ] {
        assert_eq!(output::value(&value), expected);
    }
    for (bytes, expected) in [
        (None, "unknown"),
        (Some(0), "0 B"),
        (Some(1023), "1023 B"),
        (Some(1536), "1.5 KB"),
        (Some(3 << 30), "3.0 GB"),
        (Some(5 << 40), "5.0 TB"),
        (Some(u64::MAX), "16.0 EB"),
    ] {
        assert_eq!(output::size(bytes), expected);
    }
}
