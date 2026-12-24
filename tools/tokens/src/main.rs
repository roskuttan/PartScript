fn main() {
    let o = tiktoken_rs::o200k_base().unwrap();
    let c = tiktoken_rs::cl100k_base().unwrap();
    for a in std::env::args().skip(1) {
        let s = std::fs::read_to_string(&a).unwrap_or(a.replace("\\n", "\n"));
        let t = o.encode_ordinary(&s);
        println!("o200k {} cl100k {} {}", t.len(), c.encode_ordinary(&s).len(), if s.len() < 80 { t.iter().map(|x| format!("[{}]", o.decode(vec![*x]).unwrap())).collect::<String>() } else { a });
    }
}
