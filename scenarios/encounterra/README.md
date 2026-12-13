# Checking battlesim against Encounterra

[Encounterra](https://encounterra.com) is a free D&D 2024 combat simulator.
It plays each matchup hundreds of times on a grid, which makes its win rates
directly comparable to ours. These scenarios repeat five of its runs with our
engine, to see whether the engine gives sensible answers.

```sh
cargo run --release --example validate -- scenarios/encounterra/*.yaml
cargo run --release --example validate -- --trace 3 scenarios/encounterra/party-vs-7-wolves.yaml
```

- `blocks/`: the stat blocks, written from the 2024 rules and the SRD 5.2.1.
  Ability scores, AC and hit points are copied from Encounterra's presets, so
  both simulators fight with the same numbers. Each block records what it
  leaves out in `approx`.
- `*.yaml`: the scenarios. The first side is the party.
- `reference.yaml`: Encounterra's numbers, 500 fights each, run on 2026-12-13
  with every combatant on its "balanced" tactics.

## Result

Our numbers come from 10,000 fights each with the `FocusFire` policy.
Encounterra's come from 500 fights, so their standard error is about 2 points,
and two runs of the same matchup there differed by 6 points (79% and 85%).

| Scenario | Party wins, ours | Party wins, Encounterra | PC casualty, ours | PC casualty, Encounterra | Median rounds, ours / theirs |
| --- | --- | --- | --- | --- | --- |
| Monk 3 vs ogre | 95.7% | 85.4% | 4.3% | 14.6% | 5 / 7 |
| 4 PCs vs 3 wolves | 100% | 100% | 1.0% | 0% | 1 / 2 |
| 4 PCs vs 5 wolves | 100% | 100% | 8.0% | 1.2% | 2 / 3 |
| 4 PCs vs 7 wolves | 99.8% | 100% | 15.8% | 11.8% | 4 / 4.5 |
| 4 PCs vs 9 wolves | 89.6% | 93.4% | 50.4% | 44.6% | 5 / 6 |

"PC casualty" is, for us, a fight that ends with at least one PC down or
dead. For Encounterra it is its casualty rate for the heroes' team.

**Verdict: the engine's rules check out, and the remaining gaps come from
movement and tactics, not from rules.**

- **The dice math is exact.** `tests/calibration.rs` checks hit rates, crit
  rates, advantage, a 19–20 crit range, resistance, flat reduction, a
  once-per-turn rider and a save for half against the closed-form numbers.
  All eight agree within four standard errors over 20,000 attacks each. In
  the scenarios too, every attack's hit and crit rate matches its bonus
  against its target's AC.
- **The wolf fights agree on shape and within a few points on the edge
  case.** Both simulators say the party never loses to 3 to 7 wolves and
  starts to lose to 9 (ours 10%, theirs 7%), and both see casualties climb
  steeply from 7 to 9 wolves. Our wolves do somewhat more damage and our
  fights are a round shorter, because there is no approach: in Encounterra
  the wolves start 70 feet away and the archers shoot them as they come. In
  54 of its 500 five-wolf fights no wolf ever got to bite.
- **The monk gap is Encounterra's monk playing worse, not a rule.**
  Encounterra's logs show that in every fight its monk spends its first
  Flurry of Blows (and so a third of its Focus) while still out of reach,
  takes the Disengage action about twice a fight instead of attacking, and
  spends more Focus redirecting deflected attacks. Starting our monk with 1
  Focus instead of 3 alone takes our win rate from 95.7% to 90.6%. The fight
  is very sensitive to Deflect Attacks: without it, the monk wins 23%.

## What the engine could not express

These are recorded in each stat block's `approx`, and are worth fixing:

- **A reduction that is a roll.** Deflect Attacks reduces by 1d10+6; we use
  the average, 11. Checked by hand, this changes the ogre's expected damage
  per hit by less than 0.1.
- **Per-die damage rules.** Great Weapon Fighting (treat 1s and 2s as 3s) is
  folded into a flat +1.
- **Movement and range.** Nobody approaches, retreats, dashes or kites, and
  everyone in a front line can be reached at once.
- **Concentration and dice bonuses.** Bless, Spiritual Weapon and Aid are
  left out; Hunter's Mark is a buff that never ends.
- **Effects tied to one target.** Vex (advantage on the next attack against
  the creature you hit) and Hunter's Mark (which follows one marked creature)
  apply to any target instead.

A prone creature now stands up at the start of its own turn, through a new
effect duration, `start_of_bearers_turn`. Before, an effect could only end on
the turn of whoever applied it.
