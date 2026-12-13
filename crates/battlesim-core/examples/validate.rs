//! Runs scenarios many times with the focus-fire policy and prints what they
//! come to, next to a reference simulator's numbers when there are any.
//!
//! ```text
//! cargo run --release --example validate -- scenarios/encounterra/*.yaml
//! cargo run --release --example validate -- --n 20000 --json scenarios/encounterra/monk-vs-ogre.yaml
//! cargo run --release --example validate -- --trace 7 scenarios/encounterra/monk-vs-ogre.yaml
//! ```
//!
//! `--trace SEED` prints the one fight that seed gives instead of a batch.
//!
//! A `reference.yaml` next to a scenario, keyed by the scenario's file stem,
//! supplies the numbers to compare against.

use battlesim_core::drive::{self, SeededDice};
use battlesim_core::policy::FocusFire;
use battlesim_core::sim::{Scenario, Summary, run_many};
use battlesim_core::{Engine, trace};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(serde::Deserialize, Default)]
struct Reference {
    party_win: Option<f64>,
    party_death: Option<f64>,
    rounds_median: Option<f64>,
    party_damage: Option<f64>,
    monster_damage: Option<f64>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut n = 10_000;
    let mut seed = 1;
    let mut json = false;
    let mut trace: Option<u64> = None;
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--n" => n = args.next().ok_or("--n needs a number")?.parse()?,
            "--seed" => seed = args.next().ok_or("--seed needs a number")?.parse()?,
            "--json" => json = true,
            "--trace" => trace = Some(args.next().ok_or("--trace needs a seed")?.parse()?),
            // A glob over a scenario folder picks up its reference file too.
            _ if arg.ends_with("reference.yaml") => {}
            _ => paths.push(arg.into()),
        }
    }
    if paths.is_empty() {
        return Err("give one or more scenario files".into());
    }
    for path in paths {
        let (scenario, setup) = Scenario::load(&path)?;
        if let Some(seed) = trace {
            let mut engine = Engine::new(&setup)?;
            drive::run(&mut engine, &mut FocusFire, &mut SeededDice::new(seed))?;
            print!("{}", trace::render(engine.log(), engine.state()));
            continue;
        }
        let summary = run_many(&scenario.name, &setup, &mut FocusFire, n, seed, 50)?;
        if json {
            println!("{}", serde_json::to_string_pretty(&summary)?);
            continue;
        }
        print!("{}", summary.render());
        if let Some(reference) = reference_for(&path)? {
            print!("{}", compare(&summary, &reference));
        }
        println!();
    }
    Ok(())
}

fn reference_for(path: &Path) -> Result<Option<Reference>, Box<dyn std::error::Error>> {
    let file = path.with_file_name("reference.yaml");
    let Ok(text) = std::fs::read_to_string(&file) else { return Ok(None) };
    let value: serde_json::Value = serde_saphyr::from_str(&text)?;
    let mut all: BTreeMap<String, Reference> = serde_json::from_value(value)?;
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    Ok(all.remove(stem))
}

fn compare(s: &Summary, r: &Reference) -> String {
    let party_win = s.win_rate.get(&s.party).copied().unwrap_or(0.0);
    let side_damage = |party: bool| -> f64 {
        s.combatants.iter().filter(|c| (c.side == s.party) == party).map(|c| c.damage_dealt).sum()
    };
    let rows = [
        ("party wins", Some(party_win), r.party_win, true),
        ("PC casualty", Some(s.party_casualty), r.party_death, true),
        ("median rounds", Some(f64::from(s.rounds.median)), r.rounds_median, false),
        ("party damage", Some(side_damage(true)), r.party_damage, false),
        ("monster damage", Some(side_damage(false)), r.monster_damage, false),
    ];
    let mut out = String::from("  compared with the reference:\n");
    for (label, ours, theirs, share) in rows {
        let (Some(ours), Some(theirs)) = (ours, theirs) else { continue };
        let show = |x: f64| if share { format!("{:.1}%", x * 100.0) } else { format!("{x:.1}") };
        out += &format!("    {label:<15} ours {:>7}   reference {:>7}\n", show(ours), show(theirs));
    }
    out
}
