use std::path::Path;

use clap::{Args, Subcommand};
use hb_gh_search_core::{
    SelfImprover, SelfImproverState, DEFAULT_NOVELTY_THRESHOLD, LINEAGE_LOG, METRICS_DIR,
};
use serde_json::json;

#[derive(Args, Debug)]
pub struct DevCommand {
    #[command(subcommand)]
    pub action: DevAction,
}

#[derive(Subcommand, Debug)]
pub enum DevAction {
    /// Inspect self-improver lineage + metrics state
    SelfImprover(SelfImproverArgs),
}

#[derive(Args, Debug)]
pub struct SelfImproverArgs {
    #[arg(long, default_value = LINEAGE_LOG)]
    pub lineage: String,

    #[arg(long, default_value = METRICS_DIR)]
    pub metrics_dir: String,

    /// Emit JSON summary instead of human-readable text
    #[arg(long)]
    pub json: bool,
}

pub fn run(cmd: DevCommand) -> anyhow::Result<()> {
    match cmd.action {
        DevAction::SelfImprover(args) => run_self_improver(args),
    }
}

fn run_self_improver(args: SelfImproverArgs) -> anyhow::Result<()> {
    let lineage_path = Path::new(&args.lineage);
    let state = SelfImprover::summarize(lineage_path, DEFAULT_NOVELTY_THRESHOLD)?;

    if args.json {
        print_json_summary(&state, &args)?;
    } else {
        print_human_summary(&state, &args);
    }

    Ok(())
}

fn print_human_summary(state: &SelfImproverState, args: &SelfImproverArgs) {
    println!("hb-gh-search self-improver");
    println!("Lineage log : {}", args.lineage);
    println!("Metrics dir : {}", args.metrics_dir);
    println!("Variants     : {}", state.variants.len());
    println!(
        "Recommended base : {}",
        state
            .recommended_base
            .as_deref()
            .unwrap_or("<none recorded>")
    );
    println!("Novelty threshold : {:.2}", state.novelty_threshold);
    println!("Stagnating?       : {}", state.stagnating);
    println!(
        "Under-explored    : {}",
        if state.underexplored_dimensions.is_empty() {
            "<none>".to_string()
        } else {
            state.underexplored_dimensions.join(", ")
        }
    );
    println!("--- Variants ---");
    if state.variants.is_empty() {
        println!("No variants recorded yet. Start by writing a baseline VariantRecord.");
    } else {
        for variant in &state.variants {
            println!(
                "{} (parent: {:?}) @ {} -> samples={} avg_quality={:?} tags={:?}",
                variant.id,
                variant.parent_id,
                variant.timestamp,
                variant.metrics_samples,
                variant.average_quality,
                variant.novelty_tags
            );
        }
    }
    println!("--- How to iterate ---");
    println!(
        "1. Run targeted benchmarks for a candidate change; store metrics JSON under {}.",
        args.metrics_dir
    );
    println!(
        "2. Append a VariantRecord with novelty descriptor + metrics path to {}.",
        args.lineage
    );
    println!("3. Re-run `hb-gh-search dev self-improver --json` to feed the next agent.");
}

fn print_json_summary(
    state: &SelfImproverState,
    args: &SelfImproverArgs,
) -> Result<(), serde_json::Error> {
    let payload = json!({
        "lineage": args.lineage,
        "metrics_dir": args.metrics_dir,
        "state": state,
        "instructions": [
            "Benchmark hb-gh-search manually or via automation; write MetricsSnapshot JSON per variant.",
            "Call hb-gh-search dev self-improver --json after each attempt to expose updated frontier.",
            format!(
                "Accept a variant only if quality_delta >= 0 and novelty_distance >= {:.2}.",
                state.novelty_threshold
            ),
            "Stop or pause runs when metrics plateau AND novelty distance stays low, or external budgets expire.",
        ],
    });
    println!("{}", serde_json::to_string_pretty(&payload)?);
    Ok(())
}
