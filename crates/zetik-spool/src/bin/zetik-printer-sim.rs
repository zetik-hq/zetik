//! Standalone virtual thermal printer simulator CLI binary.
//!
//! Binds loopback TCP 9100, UDP SNMP, and a local HTTP fault-injection server
//! for interactive demos and end-to-end shop-floor testing.

// Rust guideline compliant 2026-12-08

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::process::ExitCode;

use zetik_spool::{
    DEFAULT_SNMP_BIND, DEFAULT_TCP_BIND, FaultKind, VirtualPrinter, VirtualPrinterConfig,
};

/// Default local HTTP fault-injection control bind address.
const DEFAULT_HTTP_BIND: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 9180);

struct CliOptions {
    name: String,
    tcp_bind: SocketAddr,
    snmp_bind: SocketAddr,
    http_bind: SocketAddr,
    fault_kind: Option<FaultKind>,
    fault_at: Option<u64>,
    show_help: bool,
}

fn parse_args<I>(args: I) -> Result<CliOptions, String>
where
    I: IntoIterator<Item = String>,
{
    let mut opts = CliOptions {
        name: "ZETIK-SIM-01".to_owned(),
        tcp_bind: DEFAULT_TCP_BIND,
        snmp_bind: DEFAULT_SNMP_BIND,
        http_bind: DEFAULT_HTTP_BIND,
        fault_kind: None,
        fault_at: None,
        show_help: false,
    };

    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                opts.show_help = true;
                return Ok(opts);
            }
            "--name" => {
                opts.name = iter
                    .next()
                    .ok_or_else(|| "missing value for --name".to_owned())?;
            }
            "--tcp-addr" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --tcp-addr".to_owned())?;
                opts.tcp_bind = raw
                    .parse()
                    .map_err(|err| format!("invalid --tcp-addr '{raw}': {err}"))?;
            }
            "--snmp-addr" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --snmp-addr".to_owned())?;
                opts.snmp_bind = raw
                    .parse()
                    .map_err(|err| format!("invalid --snmp-addr '{raw}': {err}"))?;
            }
            "--http-addr" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --http-addr".to_owned())?;
                opts.http_bind = raw
                    .parse()
                    .map_err(|err| format!("invalid --http-addr '{raw}': {err}"))?;
            }
            "--fault-kind" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --fault-kind".to_owned())?;
                let kind = FaultKind::parse_str(&raw).map_err(|err| err.to_string())?;
                opts.fault_kind = Some(kind);
            }
            "--fault-at" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "missing value for --fault-at".to_owned())?;
                let idx = raw
                    .parse::<u64>()
                    .map_err(|err| format!("invalid --fault-at '{raw}': {err}"))?;
                opts.fault_at = Some(idx);
            }
            other => return Err(format!("unknown argument '{other}'")),
        }
    }

    if opts.fault_at.is_some() && opts.fault_kind.is_none() {
        return Err("--fault-at requires --fault-kind".to_owned());
    }

    Ok(opts)
}

fn print_help() {
    println!(
        "zetik-printer-sim - Virtual thermal printer simulator (TCP 9100 + UDP SNMP + HTTP control)\n\
         \n\
         USAGE:\n\
           zetik-printer-sim [OPTIONS]\n\
         \n\
         OPTIONS:\n\
           --name <NAME>          Printer display name (default: ZETIK-SIM-01)\n\
           --tcp-addr <IP:PORT>   Raw TCP 9100 bind address (default: 127.0.0.1:9100)\n\
           --snmp-addr <IP:PORT>  UDP SNMP bind address (default: 127.0.0.1:1161)\n\
           --http-addr <IP:PORT>  HTTP fault-injection bind address (default: 127.0.0.1:9180)\n\
           --fault-kind <KIND>    Pre-arm fault (ribbon_out|paper_out|head_open|paused|jammed|disconnect)\n\
           --fault-at <INDEX>     Trigger --fault-kind at zero-based label index\n\
           -h, --help             Show this help message"
    );
}

#[tokio::main]
async fn main() -> ExitCode {
    let opts = match parse_args(std::env::args().skip(1)) {
        Ok(o) => o,
        Err(err) => {
            eprintln!("error: {err}");
            print_help();
            return ExitCode::from(2);
        }
    };

    if opts.show_help {
        print_help();
        return ExitCode::SUCCESS;
    }

    let config = VirtualPrinterConfig::new(opts.name.clone())
        .with_tcp_bind(opts.tcp_bind)
        .with_snmp_bind(opts.snmp_bind)
        .with_http_control_bind(opts.http_bind);

    let handle = match VirtualPrinter::spawn(config).await {
        Ok(h) => h,
        Err(err) => {
            eprintln!("failed to start virtual printer: {err}");
            return ExitCode::FAILURE;
        }
    };

    if let Some(kind) = opts.fault_kind {
        if let Some(at) = opts.fault_at {
            handle.schedule_fault_at_label(at, kind).await;
        } else {
            handle.inject_fault(kind).await;
        }
    }

    println!(
        "zetik-printer-sim '{}' listening: tcp={} snmp={} http={}",
        opts.name,
        handle.tcp_addr(),
        handle.snmp_addr(),
        handle
            .http_control_addr()
            .map_or_else(|| "disabled".to_owned(), |a| a.to_string()),
    );

    if let Err(err) = tokio::signal::ctrl_c().await {
        eprintln!("signal handler error: {err}");
    }

    handle.shutdown().await;
    ExitCode::SUCCESS
}
