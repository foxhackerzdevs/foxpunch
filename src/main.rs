use std::env;
use std::net::SocketAddr;
use std::time::Duration;

use foxpunch::{RelayConfig, RelayServer};

fn print_usage(program: &str) {
    eprintln!("Usage:");
    eprintln!("  {program} [OPTIONS]");
    eprintln!();
    eprintln!("Options:");
    eprintln!("  --listen <ADDRESS>            UDP bind address (default: 0.0.0.0:8080)");
    eprintln!("  --max-sessions <N>            Most sessions held at once, 0 = unlimited (default: 100000)");
    eprintln!("  --max-sessions-per-ip <N>     Most sessions one IP address may create, 0 = unlimited (default: 128)");
    eprintln!(
        "  --session-timeout <SECONDS>   Idle time before a session is dropped (default: 60)"
    );
    eprintln!("  -h, --help                    Show this help");
}

struct Settings {
    listen: SocketAddr,
    config: RelayConfig,
}

enum Parsed {
    Run(Settings),
    Help,
}

fn number(flag: &str, value: Option<&String>) -> Result<u64, String> {
    let value = value.ok_or_else(|| format!("{flag} requires a value"))?;
    value
        .parse()
        .map_err(|_| format!("{flag} needs a whole number, got: {value}"))
}

fn parse_args(args: &[String]) -> Result<Parsed, String> {
    let mut listen = "0.0.0.0:8080".to_string();
    let mut config = RelayConfig::default();

    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "--listen" => {
                i += 1;
                listen = args.get(i).ok_or("--listen requires an address")?.clone();
            }

            "--max-sessions" => {
                i += 1;
                config.max_sessions = number("--max-sessions", args.get(i))? as usize;
            }

            "--max-sessions-per-ip" => {
                i += 1;
                config.max_sessions_per_ip = number("--max-sessions-per-ip", args.get(i))? as usize;
            }

            "--session-timeout" => {
                i += 1;
                let seconds = number("--session-timeout", args.get(i))?;
                if seconds == 0 {
                    return Err("--session-timeout must be at least 1 second".into());
                }
                config.session_timeout = Duration::from_secs(seconds);
            }

            "-h" | "--help" => return Ok(Parsed::Help),

            argument => {
                return Err(format!("unknown argument: {argument}"));
            }
        }

        i += 1;
    }

    let listen = listen
        .parse()
        .map_err(|_| format!("invalid listen address: {listen}"))?;

    Ok(Parsed::Run(Settings { listen, config }))
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let program = env::args().next().unwrap_or_else(|| "foxpunch".into());
    let args: Vec<String> = env::args().skip(1).collect();

    let settings = match parse_args(&args) {
        Ok(Parsed::Run(settings)) => settings,
        Ok(Parsed::Help) => {
            print_usage(&program);
            return Ok(());
        }
        Err(error) => {
            eprintln!("Error: {error}");
            eprintln!();
            print_usage(&program);
            std::process::exit(2);
        }
    };

    let limit = |n: usize| {
        if n == 0 {
            "unlimited".to_string()
        } else {
            n.to_string()
        }
    };

    let relay = RelayServer::bind(settings.listen, settings.config.clone()).await?;

    println!("FOX9 Relay");
    println!("Listening on {}", relay.local_addr()?);
    println!(
        "Session timeout: {} seconds",
        settings.config.session_timeout.as_secs()
    );
    println!("Session limit: {}", limit(settings.config.max_sessions));
    println!(
        "Sessions per address: {}",
        limit(settings.config.max_sessions_per_ip)
    );

    relay.run().await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn run(list: &[&str]) -> Settings {
        match parse_args(&args(list)) {
            Ok(Parsed::Run(settings)) => settings,
            _ => panic!("expected settings for {list:?}"),
        }
    }

    fn error(list: &[&str]) -> String {
        match parse_args(&args(list)) {
            Err(message) => message,
            _ => panic!("expected an error for {list:?}"),
        }
    }

    #[test]
    fn defaults() {
        let s = run(&[]);
        assert_eq!(s.listen, "0.0.0.0:8080".parse().unwrap());
        assert_eq!(s.config.session_timeout, Duration::from_secs(60));
        assert_eq!(s.config.max_sessions, 100_000);
        assert_eq!(s.config.max_sessions_per_ip, 128);
    }

    #[test]
    fn every_option_is_read() {
        let s = run(&[
            "--listen",
            "127.0.0.1:9000",
            "--max-sessions",
            "5",
            "--max-sessions-per-ip",
            "2",
            "--session-timeout",
            "7",
        ]);
        assert_eq!(s.listen, "127.0.0.1:9000".parse().unwrap());
        assert_eq!(s.config.max_sessions, 5);
        assert_eq!(s.config.max_sessions_per_ip, 2);
        assert_eq!(s.config.session_timeout, Duration::from_secs(7));
    }

    #[test]
    fn zero_disables_a_limit() {
        let s = run(&["--max-sessions", "0", "--max-sessions-per-ip", "0"]);
        assert_eq!(
            (s.config.max_sessions, s.config.max_sessions_per_ip),
            (0, 0)
        );
    }

    #[test]
    fn ipv6_listen_addresses_parse() {
        assert_eq!(
            run(&["--listen", "[::]:8080"]).listen,
            "[::]:8080".parse().unwrap()
        );
    }

    #[test]
    fn bad_input_is_rejected_with_a_message() {
        assert!(error(&["--listen"]).contains("requires"));
        assert!(error(&["--listen", "nonsense"]).contains("invalid listen address"));
        assert!(error(&["--max-sessions", "many"]).contains("whole number"));
        assert!(error(&["--max-sessions", "-1"]).contains("whole number"));
        assert!(error(&["--max-sessions"]).contains("requires"));
        assert!(error(&["--session-timeout", "0"]).contains("at least 1"));
        assert!(error(&["--wat"]).contains("unknown argument"));
    }

    #[test]
    fn help_is_recognised() {
        assert!(matches!(parse_args(&args(&["-h"])), Ok(Parsed::Help)));
        assert!(matches!(parse_args(&args(&["--help"])), Ok(Parsed::Help)));
    }
}
