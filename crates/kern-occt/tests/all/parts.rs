//! The parts of `tools/trial`, which models are asked to write, from scripts of our own. Their
//! volumes and sizes were worked out by hand, so this checks both the formulas and the kernel.
use crate::common::{all, near, run};
use std::fs::read_to_string;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/trial");

#[test]
fn own_scripts_match_the_formulas() {
    let mut parts: Vec<(String, String)> = vec![];
    for file in ["unseen.txt", "fresh.txt", "next.txt", "hard.txt"] {
        let text = read_to_string(format!("{DIR}/{file}")).unwrap().replace("\r\n", "\n");
        for t in format!("\n{text}").split("\n# ").skip(1) {
            let (name, rest) = t.split_once('\n').unwrap();
            parts.push((name.into(), rest.split_once("\n---\n").unwrap().1.into()));
        }
    }
    assert_eq!(parts.len(), 52);
    all(&parts, |(name, truth)| {
        let own = read_to_string(format!("{DIR}/own/{name}.kern")).unwrap();
        // The formulas have names of their own.
        let r = run(&format!("{own}\npart=b\nn=1\n{truth}\nprint(part.volume/v-1)\nprint(max([abs(a-b) for a,b in zip(sorted(part.size),sorted(s))]))\nprint(part.valid and part.solids==n)"));
        assert!(r.ok() && r.warnings.is_empty(), "{name}\n{r}");
        let [volume, size, sound] = [0, 1, 2].map(|i| r.output[i].1.as_str());
        near(1.0 + volume.parse::<f64>().unwrap(), 1.0, 1e-9, name);
        assert!(size.parse::<f64>().unwrap() < 1e-6 && sound == "True", "{name}\n{r}");
    });
}
