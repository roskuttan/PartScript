//! The examples in the documentation, with the output that they really have.
#[path = "../../../kern-script/tests/common/docs.rs"]
mod shared;
use shared::{blocks, examples, read};
use kern_occt::Occt;
use kern_script::{Options, Report, Runner};

type Body = <Occt as kern_script::Kernel>::Body;

fn run(src: &str, opt: &Options) -> Report<Body> { Runner::new(Occt).run(src, opt) }

fn run_all(name: &str) {
    let motor = run("motor=box(30,30,60)\nexport(motor,\"motor.step\")", &Options::default()).exports.remove(0).bytes;
    examples::<Occt>(name, &motor, true, run);
}

#[test]
fn reference_examples() { run_all("LANGUAGE.md"); }

#[test]
fn guide_examples() { run_all("LANGUAGE-LLM.md"); }

/// Every body that an example leaves behind passes all checks.
#[test]
fn examples_leave_sound_bodies() {
    use kern_script::Kernel;
    for name in ["LANGUAGE.md", "LANGUAGE-LLM.md"] {
        for (_, src) in blocks(&read(name)).iter().filter(|b| b.0 == "kern" && !b.1.contains("load(")) {
            for (n, b) in run(src, &Options::default()).bodies {
                for b in b.iter() { assert_eq!(Occt.check(b).unwrap(), Vec::<String>::new(), "{n} in\n{src}"); }
            }
        }
    }
}
