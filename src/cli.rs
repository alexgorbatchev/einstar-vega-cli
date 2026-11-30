use crate::{Error, Result, output, workflow};
use clap::builder::TypedValueParser;
use clap::parser::ValueSource;
use clap::{Arg, ArgAction, ArgGroup, ArgMatches, Command, value_parser};
use cli_command_kit::{HelpOptions, Mode};
use einstar_vega::{CancellationToken, Client};
use std::{ffi::OsString, io::Write, path::PathBuf};

pub fn help_options() -> HelpOptions {
    HelpOptions {
        skill: Some(
            cli_command_kit::SkillSource::new("alexgorbatchev/einstar-vega-cli", "main")
                .expect("the fixed skill source names a GitHub repository"),
        ),
        ..HelpOptions::default()
    }
}

pub fn command(mode: Mode) -> Command {
    let root = Command::new("vega-cli").about("Browse and download Einstar Vega scanner projects")
        .long_about("Browse scanner files interactively, inspect device information, or download projects without device registration.")
        .arg(Arg::new("version").long("version").short('V').visible_short_alias('v').action(ArgAction::SetTrue).help("Print the version"))
        .arg(Arg::new("ip").long("ip").global(true).env("VEGA_IP").default_value("").help("Device IP address or host name"))
        .arg(Arg::new("port").long("port").short('p').global(true).env("VEGA_PORT").default_value("8080").value_name("PORT:1-65535").help("Device or mock listener port"))
        .arg(Arg::new("output").long("output").short('o').global(true).env("VEGA_OUTPUT").default_value("projects").value_parser(value_parser!(OsString)).help("Directory for downloaded projects"))
        .subcommand(Command::new("device").about("Inspect the scanner").subcommand_required(true).subcommand(Command::new("inspect").about("Show hardware and firmware information")))
        .subcommand(Command::new("project").about("Browse and download projects").subcommand_required(true)
            .subcommand(Command::new("list").about("List project names, paths, and dates"))
            .subcommand(download_arguments(Command::new("download").about("Download one project or every project"))))
        .subcommand(Command::new("mock").about("Run an offline scanner simulation; `mock` alone serves it").subcommand(Command::new("serve").about("Serve synthetic scanner projects on all interfaces")))
        .subcommand(Command::new("info").about("Show hardware and firmware information, like `device inspect`"))
        .subcommand(Command::new("projects").about("List project names, paths, and dates, like `project list`"))
        .subcommand(download_arguments(Command::new("download").about("Download one project or every project, like `project download`")));
    cli_command_kit::setup(root, mode, &help_options())
        .expect("fixed command tree has no skill collision")
}

fn download_arguments(command: Command) -> Command {
    command
        .arg(
            Arg::new("name")
                .value_name("NAME")
                .help("Exact project name"),
        )
        .arg(
            Arg::new("all")
                .long("all")
                .action(ArgAction::SetTrue)
                .help("Download all projects"),
        )
        .group(
            ArgGroup::new("selection")
                .args(["name", "all"])
                .required(true),
        )
}

/// Reads a global setting. An empty environment variable counts as unset,
/// while an explicitly empty flag is kept.
fn setting<T: Clone + Send + Sync + From<&'static str> + 'static>(
    matches: &ArgMatches,
    id: &str,
    default: &'static str,
    is_empty: impl Fn(&T) -> bool,
) -> T {
    match matches.get_one::<T>(id) {
        Some(value)
            if !is_empty(value) || matches.value_source(id) == Some(ValueSource::CommandLine) =>
        {
            value.clone()
        }
        _ => T::from(default),
    }
}

/// Resolved requests; both command spellings produce the same action.
enum Action {
    Browse,
    Device,
    Projects,
    Download(Option<String>),
}

fn action(matches: &ArgMatches) -> Action {
    match matches.subcommand() {
        None => Action::Browse,
        Some(("info" | "device", _)) => Action::Device,
        Some(("projects", _)) => Action::Projects,
        Some(("download", download)) => Action::Download(download.get_one("name").cloned()),
        Some(("project", project)) => match project.subcommand_matches("download") {
            Some(download) => Action::Download(download.get_one("name").cloned()),
            None => Action::Projects,
        },
        _ => unreachable!("clap validated the command tree"),
    }
}

pub fn exit_status(error: &Error) -> u8 {
    match error {
        Error::Arguments(_) | Error::Invalid(_) => 64,
        Error::Cancelled | Error::Vega(einstar_vega::Error::Cancelled) => 130,
        Error::Partial { .. } => 6,
        Error::Download { summary, cause } => {
            if matches!(cause.as_ref(), Error::Cancelled) {
                130
            } else if summary.published > 0 {
                6
            } else {
                exit_status(cause)
            }
        }
        Error::Restoration { cause, .. } => exit_status(cause),
        Error::Shutdown { cause, shutdown } => {
            if exit_status(cause) == 6 || exit_status(shutdown) == 6 {
                6
            } else {
                exit_status(cause)
            }
        }
        _ => 1,
    }
}

pub async fn execute<I, S>(
    args: I,
    mode: Mode,
    cancel: &CancellationToken,
    out: &mut impl Write,
) -> Result<()>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString> + Clone,
{
    let mut root = command(mode);
    let matches = match root.try_get_matches_from_mut(args) {
        Ok(matches) => matches,
        Err(error)
            if matches!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            ) =>
        {
            out.write_all(error.to_string().as_bytes())?;
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    if matches.get_flag("version") {
        writeln!(out, "{}", env!("CARGO_PKG_VERSION"))?;
        return Ok(());
    }
    if cli_command_kit::write_completion(&root, &matches, out)?
        || cli_command_kit::write_skill(&root, &matches, &help_options(), out)?
    {
        return Ok(());
    }
    // Validate after Clap resolves global flags over environment defaults.
    // Typed global env parsers otherwise reject an overridden env value at
    // an ancestor command (clap-rs/clap#5588).
    let port = value_parser!(u16).range(1..).parse_ref(
        &root,
        root.get_arguments().find(|arg| arg.get_id() == "port"),
        setting(&matches, "port", "8080", String::is_empty).as_ref(),
    )?;
    if matches.subcommand_name() == Some("mock") {
        let listener =
            tokio::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, port)).await?;
        let port = listener.local_addr()?.port();
        if mode == Mode::Agent {
            writeln!(out, "mock:0.0.0.0:{port}")?;
        } else {
            writeln!(out, "Mock Vega server listening on :{port}...")?;
        }
        out.flush()?;
        crate::mock::serve(listener, cancel.clone()).await?;
        return Ok(());
    }
    let ip = setting(&matches, "ip", "", String::is_empty);
    if ip.trim().is_empty() {
        return Err(Error::Invalid(
            "--ip is required (or set VEGA_IP environment variable)".into(),
        ));
    }
    let address = if ip.contains(':') && !ip.starts_with('[') {
        format!("[{ip}]:{port}")
    } else {
        format!("{ip}:{port}")
    };
    let client = Client::new(&address).map_err(|error| match error {
        einstar_vega::Error::InvalidPath(_) => {
            Error::Invalid("invalid device host or IP address".into())
        }
        error => error.into(),
    })?;
    let output = setting(&matches, "output", "projects", |value: &OsString| {
        value.is_empty()
    });
    let output = if output.is_empty() {
        PathBuf::from(".")
    } else {
        PathBuf::from(output)
    };
    match action(&matches) {
        Action::Browse => crate::ui::run(client, output, cancel.clone()).await,
        Action::Device => {
            connect(&client, mode, cancel, out).await?;
            output::device(out, mode, &client.device_info(cancel).await?)?;
            Ok(())
        }
        Action::Projects => {
            output::projects(out, mode, client.projects(cancel).await?)?;
            Ok(())
        }
        Action::Download(name) => {
            connect(&client, mode, cancel, out).await?;
            if mode == Mode::Human {
                writeln!(out, "Successfully connected to scanner.")?;
            }
            let targets = workflow::targets(&client, name.as_deref(), cancel).await?;
            let mut report = output::DownloadReport::new(mode, &output);
            let summary =
                workflow::download_projects(&client, &output, &targets, cancel, |event| {
                    report.write(out, event)
                })
                .await?;
            if let Err(error) = report.finish(out, &summary) {
                return Err(Error::Download {
                    summary,
                    cause: Box::new(error.into()),
                });
            }
            if !summary.failures.is_empty() {
                return Err(Error::Partial {
                    completed: summary.completed,
                    failures: summary.failures.join("; "),
                });
            }
            Ok(())
        }
    }
}

async fn connect(
    client: &Client,
    mode: Mode,
    cancel: &CancellationToken,
    out: &mut impl Write,
) -> Result<()> {
    if mode == Mode::Human {
        writeln!(out, "Connecting to Einstar Vega scanner...")?;
        out.flush()?;
    }
    client.connect(cancel).await?;
    Ok(())
}
