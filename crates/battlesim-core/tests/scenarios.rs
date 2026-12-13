//! The checked-in scenarios load, and a small batch of each runs cleanly.

use battlesim_core::policy::FocusFire;
use battlesim_core::sim::{Scenario, run_many};
use std::path::Path;

#[test]
fn encounterra_scenarios_run() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios/encounterra");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !name.ends_with(".yaml") || name == "reference.yaml" {
            continue;
        }
        let (scenario, setup) = Scenario::load(&path).unwrap_or_else(|e| panic!("{e}"));
        let summary = run_many(&scenario.name, &setup, &mut FocusFire, 200, 1, 50).unwrap();
        assert_eq!(summary.capped_rate, 0.0, "{name}: a fight hit the round limit");
        seen += 1;
    }
    assert_eq!(seen, 5);
}
