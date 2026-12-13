//! Checks the engine's odds against closed-form math.
//!
//! Each test sets an attacker on a training dummy that never fights back and
//! never drops, runs a long fight with seeded dice, and compares what
//! happened with what the rules say should happen on average. A test passes
//! when the observed mean is within four standard errors of the exact one,
//! which a correct engine fails about once in 16,000 runs; with fixed seeds,
//! it either always passes or always fails.

use battlesim_core::drive::{self, SeededDice};
use battlesim_core::policy::FocusFire;
use battlesim_core::{Combatant, Config, Engine, Event, Setup, StatBlock};
use std::sync::Arc;

const ROUNDS: u32 = 20_000;

fn block(yaml: &str) -> Arc<StatBlock> {
    Arc::new(StatBlock::from_yaml(yaml).unwrap_or_else(|e| panic!("{e}")))
}

fn dummy(extra: &str) -> Arc<StatBlock> {
    block(&format!("name: Dummy\nac: 15\nhp: 100000000\n{extra}"))
}

/// A fight that runs until the round limit, since the dummy never drops.
fn long_fight(setup: &Setup, seed: u64) -> Engine {
    let config = Config { max_rounds: ROUNDS, ..Config::default() };
    let mut engine = Engine::with_rules(setup, config, Vec::new()).unwrap();
    drive::run(&mut engine, &mut FocusFire, &mut SeededDice::new(seed)).unwrap();
    engine
}

/// Per attack: whether it hit, whether it crit, and the damage it dealt.
struct Attacks {
    hits: Vec<f64>,
    crits: Vec<f64>,
    damage: Vec<f64>,
    advantage: Vec<f64>,
}

/// Runs one long fight and splits the damage the dummy took by attack. All
/// damage logged between one attack roll and the next belongs to the first.
fn run(attacker: &Arc<StatBlock>, target: &Arc<StatBlock>, seed: u64) -> Attacks {
    let setup = Setup {
        combatants: vec![Combatant::new("Attacker", "a", attacker), Combatant::new("Dummy", "b", target)],
        ..Setup::default()
    };
    let engine = long_fight(&setup, seed);
    let mut out = Attacks { hits: vec![], crits: vec![], damage: vec![], advantage: vec![] };
    for entry in engine.log().entries() {
        match &entry.event {
            Event::Hit(o) | Event::Miss(o) => {
                let hit = matches!(entry.event, Event::Hit(_));
                out.hits.push(f64::from(u8::from(hit)));
                out.crits.push(f64::from(u8::from(hit && o.crit)));
                out.advantage.push(f64::from(u8::from(o.advantage && !o.disadvantage)));
                out.damage.push(0.0);
            }
            e @ Event::Damage { target, .. } if target.0 == 1 => {
                if let Some(last) = out.damage.last_mut() {
                    *last += f64::from(e.damage_dealt());
                }
            }
            _ => {}
        }
    }
    out
}

fn check(what: &str, sample: &[f64], expected: f64) {
    let n = sample.len() as f64;
    assert!(n > 1000.0, "{what}: only {n} samples");
    let mean = sample.iter().sum::<f64>() / n;
    let var = sample.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0);
    let se = (var / n).sqrt().max(1e-9);
    let z = (mean - expected) / se;
    assert!(z.abs() < 4.0, "{what}: observed {mean:.4} over {n} samples, expected {expected:.4} (z = {z:.1})");
}

/// The chance a d20 roll plus `bonus` reaches `ac`, with a natural 1 always
/// missing and a natural `crit_on` or better always hitting.
fn p_hit(bonus: i32, ac: i32, crit_on: i32) -> f64 {
    (1..=20).filter(|&d| d != 1 && (d >= crit_on || d + bonus >= ac)).count() as f64 / 20.0
}

fn p_crit(crit_on: i32) -> f64 {
    f64::from(21 - crit_on) / 20.0
}

/// With advantage: the better of two independent chances.
fn adv(p: f64) -> f64 {
    1.0 - (1.0 - p).powi(2)
}

/// The exact mean of `f` over every roll of `count` dice of `sides`.
fn mean_over(count: u32, sides: u32, f: impl Fn(u32) -> f64) -> f64 {
    let mut sums = vec![1.0f64];
    for _ in 0..count {
        let mut next = vec![0.0; sums.len() + sides as usize];
        for (s, w) in sums.iter().enumerate() {
            for face in 1..=sides as usize {
                next[s + face] += w / f64::from(sides);
            }
        }
        sums = next;
    }
    sums.iter().enumerate().map(|(s, w)| w * f(s as u32)).sum()
}

const SWORD: &str = r#"
name: Swordsman
ac: 10
hp: 10
actions:
  - name: Longsword
    target: melee
    effect:
      - attack: {bonus: 5, on_hit: [{damage: {dice: 1d8+3, type: slashing}}]}
"#;

#[test]
fn plain_attack_matches_the_math() {
    let a = run(&block(SWORD), &dummy(""), 1);
    let (p, c) = (p_hit(5, 15, 20), p_crit(20));
    check("hit rate", &a.hits, p);
    check("crit rate", &a.crits, c);
    let hit = mean_over(1, 8, |s| f64::from(s + 3));
    let crit = mean_over(2, 8, |s| f64::from(s + 3));
    check("damage per attack", &a.damage, (p - c) * hit + c * crit);
}

#[test]
fn advantage_matches_the_math() {
    let attacker =
        block(&format!("{SWORD}traits:\n  - {{before: Attack, as: attacker, change: {{advantage: true}}}}\n"));
    let a = run(&attacker, &dummy(""), 2);
    let (p, c) = (adv(p_hit(5, 15, 20)), adv(p_crit(20)));
    check("advantage rate", &a.advantage, 1.0);
    check("hit rate", &a.hits, p);
    check("crit rate", &a.crits, c);
}

#[test]
fn disadvantage_and_advantage_cancel() {
    let attacker = block(&format!(
        "{SWORD}traits:\n  - {{before: Attack, as: attacker, change: {{advantage: true}}}}\n  - {{before: Attack, as: attacker, change: {{disadvantage: true}}}}\n"
    ));
    let a = run(&attacker, &dummy(""), 3);
    check("hit rate", &a.hits, p_hit(5, 15, 20));
}

#[test]
fn wider_crit_range_matches_the_math() {
    let attacker = block(&format!(
        "{SWORD}traits:\n  - {{before: Hit, as: attacker, when: \"event.natural >= 19\", change: {{crit: true}}}}\n"
    ));
    let a = run(&attacker, &dummy(""), 4);
    // A 19 hits this dummy anyway, so the crit range does not change hits.
    check("hit rate", &a.hits, p_hit(5, 15, 20));
    check("crit rate", &a.crits, p_crit(19));
}

#[test]
fn resistance_halves_rounding_down() {
    let a = run(&block(SWORD), &dummy("defenses: {resist: [slashing]}\n"), 5);
    let (p, c) = (p_hit(5, 15, 20), p_crit(20));
    let hit = mean_over(1, 8, |s| f64::from((s + 3) / 2));
    let crit = mean_over(2, 8, |s| f64::from((s + 3) / 2));
    check("damage per attack", &a.damage, (p - c) * hit + c * crit);
}

#[test]
fn flat_reduction_comes_off_before_resistance() {
    let target =
        dummy("defenses: {resist: [slashing]}\ntraits:\n  - {before: Damage, as: target, change: {reduce: 3}}\n");
    let a = run(&block(SWORD), &target, 6);
    let (p, c) = (p_hit(5, 15, 20), p_crit(20));
    let hit = mean_over(1, 8, |s| f64::from((s + 3).saturating_sub(3) / 2));
    let crit = mean_over(2, 8, |s| f64::from((s + 3).saturating_sub(3) / 2));
    check("damage per attack", &a.damage, (p - c) * hit + c * crit);
}

#[test]
fn once_per_turn_extra_damage_on_advantage() {
    // Sneak Attack as the rogue has it, on two attacks a turn: only the
    // first hit each turn adds it.
    let attacker = block(
        r#"
name: Duelist
ac: 10
hp: 10
resources:
  sneak_attack: {max: 1, recharge: any_turn}
actions:
  - name: Flurry
    target: melee
    tags: [finesse]
    effect:
      - attack: &strike {bonus: 5, on_hit: [{damage: {dice: 1d8+3, type: piercing}}]}
      - attack: *strike
traits:
  - {before: Attack, as: attacker, change: {advantage: true}}
  - name: Sneak Attack
    after: Hit
    as: attacker
    when: "has_tag(action, finesse) and event.advantage"
    uses: {sneak_attack: 1}
    effect: [{damage: {dice: 2d6, type: inherit}}]
"#,
    );
    let a = run(&attacker, &dummy(""), 7);
    let (p, c) = (adv(p_hit(5, 15, 20)), adv(p_crit(20)));
    let hit = mean_over(1, 8, |s| f64::from(s + 3));
    let crit = mean_over(2, 8, |s| f64::from(s + 3));
    let weapon = (p - c) * hit + c * crit;
    let sneak = (p - c) * 7.0 + c * 14.0;
    // Per turn: the first attack adds Sneak Attack when it hits; the second
    // adds it only when the first missed. Sneak Attack's dice double on a
    // crit because it rides on the hit.
    let turns: Vec<f64> = a.damage.chunks(2).map(|t| t.iter().sum()).collect();
    check("damage per turn", &turns, 2.0 * weapon + sneak + (1.0 - p) * sneak);
}

#[test]
fn save_for_half_matches_the_math() {
    let caster = block(
        r#"
name: Caster
ac: 10
hp: 10
actions:
  - name: Burn
    target: ranged
    effect:
      - save:
          ability: dex
          dc: 13
          on_fail: [{damage: {dice: 2d6, type: fire}}]
          on_success: [{damage: {dice: 2d6, type: fire, half: true}}]
"#,
    );
    let setup = Setup {
        combatants: vec![
            Combatant::new("Caster", "a", &caster),
            Combatant::new("Dummy", "b", &dummy("abilities: {dex: 14}\n")),
        ],
        ..Setup::default()
    };
    let engine = long_fight(&setup, 8);
    let damage: Vec<f64> = engine
        .log()
        .entries()
        .iter()
        .filter_map(|e| match &e.event {
            ev @ Event::Damage { .. } => Some(f64::from(ev.damage_dealt())),
            _ => None,
        })
        .collect();
    // Dex 14 is +2 against DC 13: a roll of 11 or better saves.
    let p_fail = 10.0 / 20.0;
    let full = mean_over(2, 6, f64::from);
    let half = mean_over(2, 6, |s| f64::from(s / 2));
    check("damage per cast", &damage, p_fail * full + (1.0 - p_fail) * half);
}
