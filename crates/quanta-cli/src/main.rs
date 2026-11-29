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
        println!("Use --schemas to print the command, operation, and intent recipe catalog.");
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
    let [command, flag, input] = args else {
        return Err(Error::new("invalid_request", USAGE).field("arguments"));
    };
    if flag != "--json" || input != "-" {
        return Err(Error::new("invalid_request", USAGE).field("arguments"));
    }
    let command = command
        .to_str()
        .ok_or_else(|| {
            Error::new("invalid_request", "Command name must be UTF-8").field("command")
        })?
        .parse::<Command>()?;
    let request = serde_json::from_reader(io::stdin().lock()).map_err(|error| {
        Error::new(
            "invalid_request",
            format!("Cannot read the JSON request: {error}"),
        )
        .field("json")
    })?;
    Service::new().execute(command, request)
}
