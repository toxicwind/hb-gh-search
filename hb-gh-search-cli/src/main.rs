use std::{env, net::SocketAddr};

use clap::{ArgAction, Parser, Subcommand, ValueEnum};
use colored::*;
use hb_gh_search_core::{GitHubSearchClient, SearchCategory, SearchRequest, SearchResult};
use indicatif::ProgressBar;
use tracing_subscriber::{fmt, EnvFilter};

mod dev;
mod server;

#[derive(Parser, Debug)]
#[command(
    author,
    version,
    about = "Rusty GitHub search orchestrator",
    long_about = None,
    after_help = "Example: hb-gh-search --query \"rust streaming\" --category code --per-page 6\n         Example: hb-gh-search --serve --host 0.0.0.0 --port 8877"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// GitHub search query (passed through unchanged)
    #[arg(short, long)]
    query: Option<String>,

    /// Personal access token (falls back to GITHUB_TOKEN env var)
    #[arg(long)]
    token: Option<String>,

    /// Categories to search (default: repositories+code)
    #[arg(long = "category", value_enum)]
    categories: Vec<CategoryArg>,

    /// Number of matches per category (1-50)
    #[arg(long, default_value_t = 10)]
    per_page: u32,

    /// Launch the HTTP + WebSocket server instead of running a one-off CLI query
    #[arg(long, action = ArgAction::SetTrue)]
    serve: bool,

    /// Host to bind when --serve is present
    #[arg(long, default_value = "127.0.0.1")]
    host: String,

    /// Port to bind when --serve is present
    #[arg(long, default_value_t = 8877)]
    port: u16,
}

#[derive(Subcommand, Debug)]
enum Command {
    Dev(dev::DevCommand),
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum CategoryArg {
    Repositories,
    Code,
}

impl From<CategoryArg> for SearchCategory {
    fn from(value: CategoryArg) -> Self {
        match value {
            CategoryArg::Repositories => SearchCategory::Repositories,
            CategoryArg::Code => SearchCategory::Code,
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_tracing();
    let cli = Cli::parse();
    let Cli {
        command,
        query,
        token,
        categories,
        per_page,
        serve,
        host,
        port,
    } = cli;
    if let Some(command) = command {
        match command {
            Command::Dev(cmd) => {
                dev::run(cmd)?;
                return Ok(());
            }
        }
    }

    let token = token.or_else(|| env::var("GITHUB_TOKEN").ok());

    if serve {
        let addr: SocketAddr = format!("{}:{}", host, port).parse()?;
        server::run(server::ServerConfig {
            addr,
            token,
            default_per_page: per_page,
        })
        .await?;
        return Ok(());
    }

    let query = query.expect("query required unless using --serve or dev subcommands");

    let categories: Vec<SearchCategory> = if categories.is_empty() {
        SearchCategory::defaults()
    } else {
        categories.iter().copied().map(Into::into).collect()
    };

    if categories.is_empty() {
        eprintln!("{}", "No categories selected".red());
        std::process::exit(2);
    }

    println!(
        "{}",
        format!(
            "→ Dispatching {} category searches concurrently",
            categories.len()
        )
        .bright_black()
    );
    for cat in &categories {
        println!(
            "{}",
            format!("   • {}", describe_category(cat)).bright_black()
        );
    }

    let pb = ProgressBar::new_spinner();
    pb.enable_steady_tick(std::time::Duration::from_millis(120));
    pb.set_message("GitHub search in flight");

    let client = GitHubSearchClient::new(token);
    let request = SearchRequest {
        query,
        categories,
        per_page,
    };

    let results = client.search(request).await?;
    pb.finish_and_clear();

    if results.is_empty() {
        println!("{}", "No results returned".yellow());
        return Ok(());
    }

    for (idx, result) in results.iter().enumerate() {
        print_result(idx, result);
    }

    Ok(())
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_level(false)
        .init();
}

fn print_result(idx: usize, result: &SearchResult) {
    println!(
        "{} {}",
        format!("#{:02}", idx + 1).cyan(),
        format!("{}", result.title.bold())
    );
    if let Some(subtitle) = &result.subtitle {
        if !subtitle.is_empty() {
            println!("   {} {}", "subtitle:".bright_black(), subtitle);
        }
    }
    println!(
        "   {} {} ({:.2})",
        match result.category {
            SearchCategory::Repositories => "repo".green(),
            SearchCategory::Code => "code".magenta(),
        },
        result.url,
        result.score
    );
    let breakdown = &result.score_breakdown;
    println!(
        "   score {:.2} (base {:.2} • stars {:.2} • recency {:.2} • text {:.2} • fusion {:.2})",
        result.score,
        breakdown.base,
        breakdown.stars,
        breakdown.recency,
        breakdown.text_match,
        breakdown.fusion,
    );
    if let Some(stars) = result.stars {
        println!("   ★ {}", stars);
    }
    if let Some(language) = &result.language {
        println!("   {} {}", "lang:".bright_black(), language);
    }
    if let Some(snippet) = &result.snippet {
        let trimmed = snippet.trim();
        if !trimmed.is_empty() {
            println!("   {} {}", "snippet:".bright_black(), trimmed);
        }
    }
    if !result.highlights.is_empty() {
        let preview = result.highlights.join(" | ");
        println!("   {} {}", "hits:".bright_black(), preview);
    }
}

fn describe_category(category: &SearchCategory) -> &'static str {
    match category {
        SearchCategory::Repositories => "Repositories (metadata)",
        SearchCategory::Code => "Code (text matches)",
    }
}
