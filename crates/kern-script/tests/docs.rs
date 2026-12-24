//! The documentation is tested: examples run and no word is missing. Their output is
//! compared by the tests of `kern-occt`, since it depends on the kernel.
mod common;
use common::docs::{blocks, examples, read};
use common::*;
use kern_script::{Recorder, vocabulary};

fn run_all(name: &str) { examples::<Recorder>(name, b"30 30 60", false, run_with); }

#[test]
fn reference_examples() { run_all("LANGUAGE.md"); }

#[test]
fn guide_examples() { run_all("LANGUAGE-LLM.md"); }

#[test]
fn reference_names_every_word() {
    let doc = read("LANGUAGE.md");
    // Only code counts, not prose that happens to use the word.
    let code: String = doc.split('`').enumerate().filter(|(i, _)| i % 2 == 1).map(|(_, s)| format!(" {s} ")).collect::<String>() + &blocks(&doc).into_iter().map(|b| b.1).collect::<String>();
    let has = |w: &str| code.match_indices(w).any(|(i, _)| {
        let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric() && c != '_');
        (w.starts_with('.') || edge(code[..i].chars().next_back())) && edge(code[i + w.len()..].chars().next())
    });
    let missing: Vec<String> = vocabulary().into_iter().filter(|w| !has(w)).collect();
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn every_word_is_used_in_an_example_that_runs() {
    let all = blocks(&read("LANGUAGE.md")).into_iter().filter(|b| b.0 == "kern").map(|b| b.1).collect::<String>() + &SCRIPTS.concat();
    let missing: Vec<String> = vocabulary().into_iter().filter(|w| !all.contains(w.as_str())).collect();
    // Words whose example would only repeat another one.
    let known = ["left", "cone", "sphere", "torus", "smooth", "inner", "curve", "all", "along", ".info", "XY", "YZ"];
    assert!(missing.iter().all(|w| known.contains(&w.as_str())), "{missing:?}");
}
