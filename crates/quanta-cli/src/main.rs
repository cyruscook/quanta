use std::{
    env,
    io::{self, Write},
    process::ExitCode,
};

use quanta_core::Error;
use quanta_service::{Command, ErrorEnvelope, Service};
use serde_json::{Value, json};

const USAGE: &str = "Usage: quanta <command> --json -";

fn main() -> ExitCode {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    if args == ["--help"] || args == ["-h"] {
        println!("{USAGE}\n");
        println!("Read one command request as JSON from standard input.");
        println!(
            "Review links open in Studio. For linked originals pass linked_source in JSON or --studio --linked-source PATH before --json -."
        );
        println!("Use --schemas to print the command, operation, and intent recipe catalog.");
        println!(
            "Use quanta cache stats, verify, prune [--dry-run], or clear to manage the private action cache."
        );
        for command in Command::ALL {
            println!("  {:<12} {}", command.name(), command.description());
        }
        return ExitCode::SUCCESS;
    }
    if args == ["--version"] {
        println!("quanta {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    let (code, body) = if args == ["--schemas"] {
        (ExitCode::SUCCESS, Command::catalog())
    } else {
        match execute(&args) {
            Ok(body) => (ExitCode::SUCCESS, body),
            Err(error) => {
                eprintln!("{error}");
                (ExitCode::FAILURE, json!(ErrorEnvelope { error }))
            }
        }
    };
    let mut output = io::stdout().lock();
    if let Err(error) = serde_json::to_writer(&mut output, &body)
        .and_then(|()| writeln!(output).map_err(serde_json::Error::io))
    {
        eprintln!("Cannot write the JSON response: {error}");
        return ExitCode::FAILURE;
    }
    code
}

fn execute(args: &[std::ffi::OsString]) -> Result<Value, Error> {
    if let [command, action, flags @ ..] = args
        && command == "cache"
    {
        let dry_run = match flags {
            [] => false,
            [flag] if flag == "--dry-run" => true,
            _ => {
                return Err(Error::new(
                    "invalid_request",
                    "Use cache stats, verify, prune [--dry-run], or clear",
                )
                .field("arguments"));
            }
        };
        return Service::new().cache_control(action.to_str().unwrap_or_default(), dry_run);
    }
    let invalid = || Error::new("invalid_request", USAGE).field("arguments");
    let [command, options @ .., flag, input] = args else {
        return Err(invalid());
    };
    if flag != "--json" || input != "-" {
        return Err(invalid());
    }
    let command = command
        .to_str()
        .ok_or_else(|| {
            Error::new("invalid_request", "Command name must be UTF-8").field("command")
        })?
        .parse::<Command>()?;
    let service = match options {
        [] => Service::one_shot(),
        [studio, rest @ ..]
            if studio == "--studio"
                && matches!(command, Command::ReviewLink | Command::ReviewCreate) =>
        {
            let service = Service::one_shot();
            match rest {
                [] => service,
                [flag, path] if flag == "--linked-source" && !path.is_empty() => {
                    service.with_linked_source(path.into())
                }
                _ => return Err(invalid()),
            }
        }
        _ => return Err(invalid()),
    };
    let request: Value = serde_json::from_reader(io::stdin().lock()).map_err(|error| {
        Error::new(
            "invalid_request",
            format!("Cannot read the JSON request: {error}"),
        )
        .field("json")
    })?;
    if options.len() > 1 && request.get("linked_source").is_some() {
        return Err(invalid());
    }
    service.execute(command, request)
}
