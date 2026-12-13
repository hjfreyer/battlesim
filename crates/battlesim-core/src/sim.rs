//! Many fights at once: a scenario file, a Monte Carlo runner, and the
//! numbers that summarize a batch.
//!
//! A scenario names the sides and the stat block files of who is on them.
//! The first side is the party: the summary reports its losses in detail.

use crate::data::{ACTION, BONUS_ACTION, DEATH_FAILURES, DEATH_SUCCESSES, REACTION, StatBlock};
use crate::drive::{DiceSource, Player, SeededDice, run};
use crate::engine::{Config, Engine};
use crate::event::Event;
use crate::state::{Combatant, Life, Setup};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub name: String,
    #[serde(default)]
    pub note: Option<String>,
    pub sides: Vec<SideDef>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SideDef {
    pub name: String,
    pub combatants: Vec<CombatantDef>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CombatantDef {
    /// Path to a stat block file, relative to the scenario file.
    pub block: String,
    /// Defaults to the stat block's name, numbered when `count` is above one.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default = "one")]
    pub count: u32,
    #[serde(default)]
    pub back: bool,
}

fn one() -> u32 {
    1
}

impl Scenario {
    /// Reads a scenario and every stat block it names.
    pub fn load(path: &Path) -> Result<(Scenario, Setup), String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let value: serde_json::Value = serde_saphyr::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let scenario: Scenario = serde_json::from_value(value).map_err(|e| format!("{}: {e}", path.display()))?;
        let dir = path.parent().unwrap_or(Path::new("."));
        let mut blocks: BTreeMap<String, Arc<StatBlock>> = BTreeMap::new();
        let mut combatants = Vec::new();
        for side in &scenario.sides {
            for c in &side.combatants {
                let block = match blocks.get(&c.block) {
                    Some(b) => b.clone(),
                    None => {
                        let file = dir.join(&c.block);
                        let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
                        let b = Arc::new(StatBlock::from_yaml(&text).map_err(|e| format!("{}: {e}", file.display()))?);
                        blocks.insert(c.block.clone(), b.clone());
                        b
                    }
                };
                let base = c.name.clone().unwrap_or_else(|| block.name.clone());
                for i in 0..c.count {
                    let name = if c.count > 1 { format!("{base} {}", i + 1) } else { base.clone() };
                    let mut combatant = Combatant::new(&name, &side.name, &block);
                    if c.back {
                        combatant = combatant.back();
                    }
                    combatants.push(combatant);
                }
            }
        }
        Ok((scenario, Setup { combatants, ..Setup::default() }))
    }
}

/// Pools that every creature refills each turn. Spending them is not a cost
/// worth reporting.
const ECONOMY: &[&str] = &[ACTION, BONUS_ACTION, REACTION, DEATH_SUCCESSES, DEATH_FAILURES];

/// One creature's part in one fight.
#[derive(Clone, Debug, Default)]
pub struct Part {
    pub damage_dealt: u32,
    pub damage_taken: u32,
    pub times_dropped: u32,
    pub died: bool,
    /// Standing (not down, not dead) when the fight ended.
    pub standing: bool,
    pub hp_left: u32,
    pub spent: BTreeMap<String, u32>,
}

/// One attack roll's result, for checking odds against the math.
#[derive(Clone, Debug, Default, Serialize)]
pub struct AttackTally {
    pub attacks: u32,
    pub hits: u32,
    pub crits: u32,
    pub advantage: u32,
    pub disadvantage: u32,
}

#[derive(Clone, Debug)]
pub struct Fight {
    pub winner: Option<String>,
    pub rounds: u32,
    /// Stopped at the round limit with both sides standing.
    pub capped: bool,
    pub parts: Vec<Part>,
    /// By attacker's stat block name and action name.
    pub attacks: BTreeMap<(String, String), AttackTally>,
}

/// Runs one fight to its end, or to a draw at `max_rounds`, and reads what
/// happened off the log.
pub fn fight(
    setup: &Setup,
    player: &mut dyn Player,
    dice: &mut dyn DiceSource,
    max_rounds: u32,
) -> Result<Fight, String> {
    let config = Config { max_rounds, ..Config::default() };
    let mut engine = Engine::with_rules(setup, config, Vec::new())?;
    run(&mut engine, player, dice).map_err(|e| e.to_string())?;
    // The engine calls a fight that reaches the round limit a draw.
    let capped = engine.state().winner.is_none() && engine.state().round >= max_rounds;
    if let Some(fault) = engine.fault() {
        return Err(format!("the engine stopped the fight: {fault:?}"));
    }
    Ok(read(&engine, capped))
}

fn read(engine: &Engine, capped: bool) -> Fight {
    let state = engine.state();
    let mut parts: Vec<Part> = state.creatures.iter().map(|_| Part::default()).collect();
    let mut attacks: BTreeMap<(String, String), AttackTally> = BTreeMap::new();
    for entry in engine.log().entries() {
        match &entry.event {
            e @ Event::Damage { target, source, .. } => {
                let dealt = e.damage_dealt();
                parts[target.0 as usize].damage_taken += dealt;
                if let Some(s) = source {
                    parts[s.0 as usize].damage_dealt += dealt;
                }
            }
            Event::Dropped { who } => parts[who.0 as usize].times_dropped += 1,
            Event::Died { who } => parts[who.0 as usize].died = true,
            Event::ResourceSpent { who, resource, n } if !ECONOMY.contains(&resource.as_str()) => {
                *parts[who.0 as usize].spent.entry(resource.clone()).or_default() += n;
            }
            Event::Hit(o) | Event::Miss(o) => {
                let name = state.creature(o.attacker).block.name.clone();
                let tally = attacks.entry((name, o.action.clone())).or_default();
                tally.attacks += 1;
                if matches!(entry.event, Event::Hit(_)) {
                    tally.hits += 1;
                }
                tally.crits += u32::from(o.crit && matches!(entry.event, Event::Hit(_)));
                tally.advantage += u32::from(o.advantage && !o.disadvantage);
                tally.disadvantage += u32::from(o.disadvantage && !o.advantage);
            }
            _ => {}
        }
    }
    for c in &state.creatures {
        let p = &mut parts[c.id.0 as usize];
        p.standing = c.life == Life::Alive;
        p.hp_left = c.hp;
        p.died |= c.life == Life::Dead;
    }
    Fight { winner: if capped { None } else { state.winner.clone() }, rounds: state.round, capped, parts, attacks }
}

/// What a batch of fights comes to.
#[derive(Clone, Debug, Serialize)]
pub struct Summary {
    pub scenario: String,
    pub fights: u32,
    pub party: String,
    /// Share of fights each side won. Draws and capped fights count for no one.
    pub win_rate: BTreeMap<String, f64>,
    pub capped_rate: f64,
    pub rounds: Spread,
    /// Share of fights in which every member of the party ended down or dead.
    pub party_wiped: f64,
    /// Share of fights in which at least one party member died.
    pub party_death: f64,
    /// Share of fights in which at least one party member ended down or
    /// dead. A fight the party loses ends with them down, before any death
    /// saves run out, so this is the closer match to a casualty count.
    pub party_casualty: f64,
    /// Share of fights by how many party members died: index 0 is none.
    pub party_deaths: Vec<f64>,
    /// Party members dropped to 0 at least once, per fight.
    pub party_dropped_mean: f64,
    /// Party hit points left at the end, as a share of their maximum.
    pub party_hp_left: f64,
    pub combatants: Vec<CombatantSummary>,
    pub attacks: Vec<AttackSummary>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Spread {
    pub mean: f64,
    pub min: u32,
    pub median: u32,
    pub max: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct CombatantSummary {
    pub name: String,
    pub side: String,
    pub damage_dealt: f64,
    pub damage_taken: f64,
    /// Share of fights in which it dropped to 0 at least once.
    pub dropped: f64,
    pub died: f64,
    /// Share of fights it ended on its feet.
    pub standing: f64,
    /// Mean spent per fight, by resource.
    pub spent: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AttackSummary {
    pub attacker: String,
    pub action: String,
    pub attacks: u32,
    pub hit_rate: f64,
    pub crit_rate: f64,
    pub advantage_rate: f64,
    pub disadvantage_rate: f64,
}

/// Runs `n` fights with seeds `seed`, `seed + 1`, ... and summarizes them.
pub fn run_many(
    scenario: &str,
    setup: &Setup,
    player: &mut dyn Player,
    n: u32,
    seed: u64,
    max_rounds: u32,
) -> Result<Summary, String> {
    let fights: Vec<Fight> = (0..n)
        .map(|i| fight(setup, player, &mut SeededDice::new(seed.wrapping_add(u64::from(i))), max_rounds))
        .collect::<Result<_, _>>()?;
    Ok(summarize(scenario, setup, &fights))
}

pub fn summarize(scenario: &str, setup: &Setup, fights: &[Fight]) -> Summary {
    let n = fights.len().max(1) as f64;
    let party = setup.combatants.first().map(|c| c.side.clone()).unwrap_or_default();
    let members: Vec<usize> =
        setup.combatants.iter().enumerate().filter(|(_, c)| c.side == party).map(|(i, _)| i).collect();
    let share = |test: &dyn Fn(&Fight) -> bool| fights.iter().filter(|f| test(f)).count() as f64 / n;

    let mut win_rate = BTreeMap::new();
    for c in &setup.combatants {
        let side = c.side.clone();
        win_rate.entry(side.clone()).or_insert_with(|| share(&|f| f.winner.as_deref() == Some(side.as_str())));
    }

    let mut rounds: Vec<u32> = fights.iter().map(|f| f.rounds).collect();
    rounds.sort_unstable();
    let spread = Spread {
        mean: rounds.iter().map(|&r| f64::from(r)).sum::<f64>() / n,
        min: rounds.first().copied().unwrap_or(0),
        median: rounds.get(rounds.len() / 2).copied().unwrap_or(0),
        max: rounds.last().copied().unwrap_or(0),
    };

    let mut party_deaths = vec![0.0; members.len() + 1];
    for f in fights {
        party_deaths[members.iter().filter(|&&i| f.parts[i].died).count()] += 1.0 / n;
    }
    let max_hp: u32 = members.iter().map(|&i| setup.combatants[i].block.hp).sum();

    let combatants = setup
        .combatants
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut spent: BTreeMap<String, f64> = BTreeMap::new();
            for f in fights {
                for (k, v) in &f.parts[i].spent {
                    *spent.entry(k.clone()).or_default() += f64::from(*v) / n;
                }
            }
            CombatantSummary {
                name: c.name.clone(),
                side: c.side.clone(),
                damage_dealt: fights.iter().map(|f| f64::from(f.parts[i].damage_dealt)).sum::<f64>() / n,
                damage_taken: fights.iter().map(|f| f64::from(f.parts[i].damage_taken)).sum::<f64>() / n,
                dropped: share(&|f| f.parts[i].times_dropped > 0),
                died: share(&|f| f.parts[i].died),
                standing: share(&|f| f.parts[i].standing),
                spent,
            }
        })
        .collect();

    let mut tallies: BTreeMap<(String, String), AttackTally> = BTreeMap::new();
    for f in fights {
        for (k, t) in &f.attacks {
            let sum = tallies.entry(k.clone()).or_default();
            sum.attacks += t.attacks;
            sum.hits += t.hits;
            sum.crits += t.crits;
            sum.advantage += t.advantage;
            sum.disadvantage += t.disadvantage;
        }
    }
    let rate = |x: u32, of: u32| if of == 0 { 0.0 } else { f64::from(x) / f64::from(of) };
    let attacks = tallies
        .into_iter()
        .map(|((attacker, action), t)| AttackSummary {
            attacker,
            action,
            attacks: t.attacks,
            hit_rate: rate(t.hits, t.attacks),
            crit_rate: rate(t.crits, t.attacks),
            advantage_rate: rate(t.advantage, t.attacks),
            disadvantage_rate: rate(t.disadvantage, t.attacks),
        })
        .collect();

    Summary {
        scenario: scenario.to_string(),
        fights: fights.len() as u32,
        party: party.clone(),
        win_rate,
        capped_rate: share(&|f| f.capped),
        rounds: spread,
        party_wiped: share(&|f| members.iter().all(|&i| !f.parts[i].standing)),
        party_death: share(&|f| members.iter().any(|&i| f.parts[i].died)),
        party_casualty: share(&|f| members.iter().any(|&i| !f.parts[i].standing)),
        party_deaths,
        party_dropped_mean: fights
            .iter()
            .map(|f| members.iter().filter(|&&i| f.parts[i].times_dropped > 0).count() as f64)
            .sum::<f64>()
            / n,
        party_hp_left: if max_hp == 0 {
            0.0
        } else {
            fights.iter().map(|f| members.iter().map(|&i| f64::from(f.parts[i].hp_left)).sum::<f64>()).sum::<f64>()
                / n
                / f64::from(max_hp)
        },
        combatants,
        attacks,
    }
}

impl Summary {
    /// A short plain-text rendering.
    pub fn render(&self) -> String {
        let pct = |x: f64| format!("{:.1}%", x * 100.0);
        let mut out = format!("{} ({} fights)\n", self.scenario, self.fights);
        for (side, rate) in &self.win_rate {
            out += &format!("  {side} wins: {}\n", pct(*rate));
        }
        if self.capped_rate > 0.0 {
            out += &format!("  hit the round limit: {}\n", pct(self.capped_rate));
        }
        out += &format!(
            "  rounds: mean {:.2}, min {}, median {}, max {}\n",
            self.rounds.mean, self.rounds.min, self.rounds.median, self.rounds.max
        );
        out += &format!(
            "  {}: wiped {}, any death {}, any down at the end {}, dropped per fight {:.2}, hp left {}\n",
            self.party,
            pct(self.party_wiped),
            pct(self.party_death),
            pct(self.party_casualty),
            self.party_dropped_mean,
            pct(self.party_hp_left)
        );
        for c in &self.combatants {
            let spent: Vec<String> = c.spent.iter().map(|(k, v)| format!("{k} {v:.2}")).collect();
            out += &format!(
                "  {:<14} dealt {:>6.1}  taken {:>6.1}  dropped {:>6}  died {:>6}  standing {:>6}{}\n",
                c.name,
                c.damage_dealt,
                c.damage_taken,
                pct(c.dropped),
                pct(c.died),
                pct(c.standing),
                if spent.is_empty() { String::new() } else { format!("  spent {}", spent.join(", ")) }
            );
        }
        for a in &self.attacks {
            out += &format!(
                "  {:<14} {:<16} n {:>7}  hit {:>6}  crit {:>5}  adv {:>6}  dis {:>6}\n",
                a.attacker,
                a.action,
                a.attacks,
                pct(a.hit_rate),
                pct(a.crit_rate),
                pct(a.advantage_rate),
                pct(a.disadvantage_rate)
            );
        }
        out
    }
}
