//! A first real policy: focus fire, heal the fallen, take every reaction.
//!
//! It plays the way a reasonable table plays a simple fight, not optimally.
//! It reads the stat block for what each action does, so a stat block's
//! action order is its preference order: put the action you would rather use
//! first.

use crate::data::{ActionDef, Cost, Node, TargetRule};
use crate::drive::Player;
use crate::engine::Engine;
use crate::event::{Choice, Constraint};
use crate::state::{Id, Life, State};

/// Each turn it:
///
/// 1. Heals an ally who is down, with the first healing action that can.
/// 2. Heals itself with a self-only healing action when at half hit points
///    or less.
/// 3. Uses a free action that gives back a spent action (Action Surge).
/// 4. Uses every other action it can afford, in stat block order, aimed at
///    the standing enemy with the fewest hit points. Downed enemies are
///    attacked only when nobody else is left. An action aimed at itself is
///    skipped when the effects it applies are already on it.
/// 5. Ends its turn.
///
/// It says yes to every optional rule: reactions, Sneak Attack, riders.
/// Healing actions are never used for anything but the cases above, so a
/// healer keeps its slots for when someone drops.
#[derive(Clone, Copy, Debug, Default)]
pub struct FocusFire;

impl Player for FocusFire {
    fn choose(&mut self, engine: &Engine, actor: Id, constraint: &Constraint, options: &[Choice]) -> Choice {
        let state = engine.state();
        let pick = match constraint {
            Constraint::React { .. } => Some(Choice::React(true)),
            Constraint::Target { .. } => {
                let ids: Vec<Id> = options
                    .iter()
                    .filter_map(|c| match c {
                        Choice::Target(id) => Some(*id),
                        _ => None,
                    })
                    .collect();
                weakest_enemy(state, actor, &ids).or_else(|| ids.first().copied()).map(Choice::Target)
            }
            Constraint::Step => step(state, actor, options),
        };
        pick.filter(|c| options.contains(c)).unwrap_or_else(|| fallback(options))
    }
}

fn step(state: &State, actor: Id, options: &[Choice]) -> Option<Choice> {
    let me = state.creature(actor);
    let block = &me.block;
    // Each action the engine offers, with the targets it offers it at.
    let offered = |def: &ActionDef| -> Option<Vec<Id>> {
        let targets: Vec<Id> = options
            .iter()
            .filter_map(|c| match c {
                Choice::Act { action, targets } if *action == def.name => Some(targets.first().copied()),
                _ => None,
            })
            .flatten()
            .collect();
        let untargeted = options
            .iter()
            .any(|c| matches!(c, Choice::Act { action, targets } if *action == def.name && targets.is_empty()));
        (untargeted || !targets.is_empty()).then_some(targets)
    };
    let act = |def: &ActionDef, target: Option<Id>| Choice::Act {
        action: def.name.clone(),
        targets: target.into_iter().collect(),
    };

    // 1. Someone on our side is down.
    for def in block.actions.iter().filter(|d| heals(d) && d.target == TargetRule::Ally) {
        let Some(targets) = offered(def) else { continue };
        let down = targets.iter().copied().filter(|&t| state.creature(t).life == Life::Down).min_by_key(|&t| t.0);
        if let Some(t) = down {
            return Some(act(def, Some(t)));
        }
    }

    // 2. Patch ourselves up.
    if me.hp * 2 <= block.hp {
        for def in block.actions.iter().filter(|d| heals(d) && d.target == TargetRule::Me) {
            if offered(def).is_some() {
                return Some(act(def, Some(actor)));
            }
        }
    }

    // 3. Get an action back once it is spent.
    for def in block.actions.iter().filter(|d| d.cost == Cost::Free && restores_action(d)) {
        if me.resource(crate::data::ACTION) == 0 && offered(def).is_some() {
            return Some(act(def, (def.target == TargetRule::Me).then_some(actor)));
        }
    }

    // 4. Hurt someone.
    for def in block.actions.iter().filter(|d| !heals(d) && d.cost != Cost::Free) {
        let Some(targets) = offered(def) else { continue };
        match def.target {
            TargetRule::None => return Some(act(def, None)),
            TargetRule::Me if !already_applied(me, def) => return Some(act(def, Some(actor))),
            TargetRule::Me => continue,
            TargetRule::Ally => continue,
            TargetRule::Melee | TargetRule::Ranged => {
                if let Some(t) = weakest_enemy(state, actor, &targets) {
                    return Some(act(def, Some(t)));
                }
            }
        }
    }

    Some(Choice::EndTurn)
}

/// The enemy among `ids` to hit: standing before downed, then the fewest hit
/// points, then the first in the fight's order.
fn weakest_enemy(state: &State, actor: Id, ids: &[Id]) -> Option<Id> {
    ids.iter().copied().filter(|&id| state.is_enemy(actor, id)).min_by_key(|&id| {
        let c = state.creature(id);
        (c.life != Life::Alive, c.hp, id.0)
    })
}

fn fallback(options: &[Choice]) -> Choice {
    options.iter().find(|c| **c == Choice::EndTurn).unwrap_or(&options[0]).clone()
}

/// True when the action's effect restores hit points anywhere in it.
pub fn heals(def: &ActionDef) -> bool {
    fn any(nodes: &[Node]) -> bool {
        nodes.iter().any(|n| match n {
            Node::Heal(_) => true,
            Node::Attack(a) => any(&a.on_hit) || any(&a.on_miss),
            Node::Save(s) => any(&s.on_fail) || any(&s.on_success),
            Node::If(i) => any(&i.then) || any(&i.otherwise),
            _ => false,
        })
    }
    any(&def.effect)
}

/// True when every effect the action would put on its user is already
/// there, so using it again changes nothing. Hunter's Mark, cast once.
fn already_applied(me: &crate::state::Creature, def: &ActionDef) -> bool {
    let labels: Vec<&str> = def
        .effect
        .iter()
        .filter_map(|n| match n {
            Node::Apply(e) => Some(e.label()),
            _ => None,
        })
        .collect();
    !labels.is_empty() && labels.iter().all(|l| me.has_condition(l))
}

fn restores_action(def: &ActionDef) -> bool {
    def.effect.iter().any(|n| matches!(n, Node::Restore(r) if r.resource == crate::data::ACTION))
}
