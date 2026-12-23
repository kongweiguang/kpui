// @author kongweiguang

//! Standalone MCP stdio sidecar for a running authenticated KPUI inspect endpoint.

#![allow(
    clippy::print_stdout,
    reason = "CLI status banner and MCP stdio protocol output"
)]

mod json;
mod mcp;
mod tools;

use kpui_inspect::{INSPECT_WIRE_VERSION, InspectClient, SessionToken};
use std::error::Error;
use std::io::{self, BufReader, BufWriter};
use std::net::SocketAddr;

struct CliArguments {
    addr: Option<String>,
    token: Option<String>,
    stdio: bool,
}

fn main() -> Result<(), Box<dyn Error>> {
    let arguments = parse_arguments()?;
    let addr_text = arguments
        .addr
        .or_else(|| std::env::var("KPUI_INSPECT_ADDR").ok());
    let token_text = arguments
        .token
        .or_else(|| std::env::var("KPUI_INSPECT_TOKEN").ok());
    let Some(addr_text) = addr_text else {
        if arguments.stdio {
            return Err(invalid_input("--stdio requires --addr or KPUI_INSPECT_ADDR").into());
        }
        println!(
            "{{\"service\":\"kpui_mcp\",\"wire_version\":{INSPECT_WIRE_VERSION},\"status\":\"ready\"}}"
        );
        return Ok(());
    };
    let token_text = token_text.ok_or_else(|| {
        invalid_input("--token or KPUI_INSPECT_TOKEN is required with an address")
    })?;
    let addr: SocketAddr = addr_text.parse()?;
    let token = SessionToken::from_hex(&token_text)
        .ok_or_else(|| invalid_input("inspect token must contain 64 hexadecimal characters"))?;
    let mut client = InspectClient::connect(addr, &token)?;
    let stdin = io::stdin();
    let stdout = io::stdout();
    mcp::serve_stdio(
        &mut client,
        BufReader::new(stdin.lock()),
        BufWriter::new(stdout.lock()),
    )?;
    Ok(())
}

fn parse_arguments() -> Result<CliArguments, Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let mut addr = None;
    let mut token = None;
    let mut stdio = false;
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--addr" => {
                addr = Some(
                    args.next()
                        .ok_or_else(|| invalid_input("--addr requires an ip:port value"))?,
                );
            }
            "--token" => {
                token = Some(
                    args.next()
                        .ok_or_else(|| invalid_input("--token requires a hexadecimal value"))?,
                );
            }
            "--stdio" => stdio = true,
            "--probe" => {}
            _ => {
                return Err(invalid_input(
                    "supported arguments are --addr, --token, --stdio, and --probe",
                )
                .into());
            }
        }
    }
    Ok(CliArguments { addr, token, stdio })
}

fn invalid_input(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

#[cfg(test)]
mod tests;
