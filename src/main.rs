mod protocol;
mod relay;
mod session;

use std::env;
use std::net::SocketAddr;

use tokio::net::UdpSocket;

use relay::RelayServer;

fn print_usage(program: &str) {
    eprintln!("Usage:");
    eprintln!("  {program} [--listen <ADDRESS>]");
    eprintln!();
    eprintln!("Options:");
    eprintln!("  --listen <ADDRESS>   UDP bind address (default: 0.0.0.0:8080)");
    eprintln!("  -h, --help            Show this help");
}

fn parse_args() -> Result<SocketAddr, String> {
    let args: Vec<String> = env::args().collect();

    let mut listen = "0.0.0.0:8080".to_string();

    let mut i = 1;

    while i < args.len() {
        match args[i].as_str() {
            "--listen" => {
                i += 1;

                if i >= args.len() {
                    return Err("--listen requires an address".into());
                }

                listen = args[i].clone();
            }

            "-h" | "--help" => {
                print_usage(&args[0]);
                std::process::exit(0);
            }

            argument => {
                return Err(format!("unknown argument: {argument}"));
            }
        }

        i += 1;
    }

    listen
        .parse()
        .map_err(|_| format!("invalid listen address: {listen}"))
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let listen = match parse_args() {
        Ok(address) => address,
        Err(error) => {
            eprintln!("Error: {error}");
            eprintln!();
            print_usage(&env::args().next().unwrap_or_else(|| "foxpunch".into()));
            std::process::exit(2);
        }
    };

    let socket = UdpSocket::bind(listen).await?;

    println!("FOX9 Relay");
    println!("Listening on {}", socket.local_addr()?);
    println!(
        "Session timeout: {} seconds",
        session::SESSION_TIMEOUT_SECS
    );

    let relay = RelayServer::new(socket);
    relay.run().await
}
