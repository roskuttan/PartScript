//! Runs or formats a script with the test kernel: `cargo run --example record -- [fmt] file`.
//! Shapes are only recorded, so volumes are rough; see `Recorder`.
use kern_script::{Options, Recorder, Runner, format};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (fmt, file) = match &args[..] { [f] => (false, f), [w, f] if w == "fmt" => (true, f), _ => return Err("usage: record [fmt] file".into()) };
    let src = std::fs::read_to_string(file)?;
    if fmt {
        match format(&src) { Ok(s) => print!("{s}"), Err(e) => e.iter().for_each(|d| println!("{d}")) }
        return Ok(());
    }
    print!("{}", Runner::new(Recorder::default()).run(&src, &Options::default()));
    Ok(())
}
