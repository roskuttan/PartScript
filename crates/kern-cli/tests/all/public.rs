//! What people meet first has to be true: the skill, the examples and the page at the front.
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("../..") }
fn read(name: &str) -> String { std::fs::read_to_string(root().join(name)).unwrap_or_else(|e| panic!("{name}: {e}")) }

fn run(script: &Path, out: &str) -> String {
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join(out);
    std::fs::create_dir_all(&out).unwrap();
    let r = Command::new(env!("CARGO_BIN_EXE_kern")).arg("run").arg("--out").arg(&out).arg(script).output().unwrap();
    let text = String::from_utf8(r.stdout).unwrap();
    assert!(r.status.success(), "{}\n{text}{}", script.display(), String::from_utf8_lossy(&r.stderr));
    for f in text.lines().filter_map(|l| l.strip_prefix("exported ")) { assert!(std::fs::metadata(out.join(f)).unwrap().len() > 500, "{f}"); }
    text
}

/// The skill holds the language guide word for word, so that a model does not have to ask for it.
#[test]
fn the_skill_teaches_the_language_of_this_version() {
    let (skill, guide) = (read("skill/partscript/SKILL.md"), read("docs/LANGUAGE-LLM.md"));
    let (_, body) = guide.split_once('\n').unwrap();
    assert!(skill.starts_with("---\nname: partscript\ndescription: \"") && skill.ends_with(&format!("\n## The language\n{body}")), "put docs/LANGUAGE-LLM.md at the end of the skill again");
}

#[test]
fn the_examples_run() {
    let mut names: Vec<_> = std::fs::read_dir(root().join("examples")).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "kern")).collect();
    names.sort();
    assert!(names.len() >= 3);
    for n in names { let text = run(&n, "examples"); assert!(!text.contains("warning") && text.contains(".png"), "{}\n{text}", n.display()); }
}

/// The first script in the readme gives the answer that stands below it.
#[test]
fn the_readme_tells_the_truth() {
    let page = read("README.md");
    let block = |kind: &str| page.split_once(&format!("```{kind}\n")).unwrap().1.split_once("```").unwrap().0.to_string();
    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join("readme.kern");
    std::fs::write(&file, block("kern")).unwrap();
    assert_eq!(run(&file, "readme"), block("text"));
}
