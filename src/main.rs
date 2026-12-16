mod api;
mod check;
mod clock;
mod error;
mod outcome;
mod output;
mod types;

use std::process::ExitCode;
use std::time::Duration;

use clap::{Args, CommandFactory, Parser, Subcommand};

use crate::api::{Client, UreqTransport};
use crate::check::{Report, run_check};
use crate::clock::{Clock, SystemClock};
use crate::error::Error;
use crate::outcome::error_outcome;
use crate::types::{FailOn, StartRequest};

/// Default Halcyon API
const DEFAULT_API_URL: &str = "https://api.halcyon.omni.dev";

/// Hosts a key may be sent to over plain http, for local testing
const LOCAL_HOSTS: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];

#[derive(Parser)]
#[command(name = "halcyon")]
#[command(about = "Check a site or preview deployment with Halcyon")]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Audit a URL and exit 0 when it passes, 1 when it fails, 2 on an error.
    /// Reads the workspace API key from `HALCYON_API_KEY`
    Check(CheckArgs),
    /// Print a shell completion script (bash, zsh, fish, ...)
    Completions {
        /// Shell to generate completions for
        shell: clap_complete::Shell,
    },
}

#[derive(Args)]
struct CheckArgs {
    /// URL to audit, such as a preview deployment. Optional with --site
    #[arg(required_unless_present = "site")]
    url: Option<String>,
    /// Slug of a saved Halcyon site, to compare with its latest audit. Lets the
    /// URL be any public host
    #[arg(long)]
    site: Option<String>,
    /// What fails the check
    #[arg(long, value_enum, default_value_t = FailOn::NewSerious)]
    fail_on: FailOn,
    /// Most pages to crawl (default 10, capped by your plan)
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    max_pages: Option<u32>,
    /// Minutes to wait for the verdict
    #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u64).range(1..))]
    timeout_minutes: u64,
    /// Print the result as JSON on stdout
    #[arg(long)]
    json: bool,
    /// Halcyon API URL
    #[arg(long, env = "HALCYON_API_URL", default_value = DEFAULT_API_URL)]
    api_url: String,
}

/// Check the API URL, so a key is only ever sent over https
fn api_url_of(value: &str) -> Result<String, Error> {
    let invalid = || Error::Input("--api-url must be an https URL".to_string());
    let trimmed = value.trim().trim_end_matches('/');
    let (scheme, rest) = trimmed.split_once("://").ok_or_else(invalid)?;
    let authority = rest.split('/').next().unwrap_or_default();
    let host = authority.find(']').map_or_else(
        || authority.split(':').next().unwrap_or_default(),
        |end| &authority[..=end],
    );

    if host.is_empty() {
        return Err(invalid());
    }

    match scheme {
        "https" => Ok(trimmed.to_string()),
        "http" if LOCAL_HOSTS.contains(&host) => Ok(trimmed.to_string()),
        _ => Err(invalid()),
    }
}

/// The workspace API key, from the environment only (never an argument, so it
/// stays out of shell history)
fn api_key() -> Result<String, Error> {
    std::env::var("HALCYON_API_KEY")
        .ok()
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
        .ok_or(Error::MissingKey)
}

fn check(args: CheckArgs) -> ExitCode {
    // Progress goes to stderr, so stdout carries only the report (or JSON)
    let log = |message: &str| eprintln!("{message}");

    let report = match (api_key(), api_url_of(&args.api_url)) {
        (Err(err), _) | (_, Err(err)) => Report {
            outcome: error_outcome(err.to_string()),
            audit_id: None,
            app_url: None,
            status: None,
            raw: None,
        },
        (Ok(api_key), Ok(api_url)) => {
            let clock = SystemClock::new();
            let transport = UreqTransport::new();
            let client = Client {
                api_url,
                api_key,
                transport: &transport,
                clock: &clock,
                deadline: clock.now() + Duration::from_secs(args.timeout_minutes * 60),
                log: &log,
            };
            let request = StartRequest {
                url: args.url.map(|url| url.trim().to_string()),
                site: args.site.map(|site| site.trim().to_string()),
                fail_on: Some(args.fail_on),
                max_pages: args.max_pages,
            };

            run_check(&client, &request, args.timeout_minutes)
        }
    };

    if args.json {
        println!("{}", output::render_json(&report));
    } else {
        print!("{}", output::render_human(&report));
    }

    ExitCode::from(report.outcome.exit_code)
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Commands::Check(args) => check(args),
        Commands::Completions { shell } => {
            let mut cmd = Cli::command();
            let name = cmd.get_name().to_string();
            clap_complete::generate(shell, &mut cmd, name, &mut std::io::stdout());
            ExitCode::SUCCESS
        }
    }
}

#[cfg(test)]
mod tests {
    use super::api_url_of;

    #[test]
    fn api_url_must_be_https_or_local_http() {
        assert_eq!(
            api_url_of("https://api.halcyon.omni.dev/").unwrap(),
            "https://api.halcyon.omni.dev"
        );
        assert_eq!(api_url_of("http://localhost:4000").unwrap(), "http://localhost:4000");
        assert_eq!(api_url_of("http://127.0.0.1:4000/").unwrap(), "http://127.0.0.1:4000");
        assert!(api_url_of("http://api.example.com").is_err());
        assert!(api_url_of("http://localhost.example.com").is_err());
        assert!(api_url_of("ftp://api.example.com").is_err());
        assert!(api_url_of("api.example.com").is_err());
        assert_eq!(api_url_of("http://[::1]:4000").unwrap(), "http://[::1]:4000");
    }
}
