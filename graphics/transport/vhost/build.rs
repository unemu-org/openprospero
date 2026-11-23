// SPDX-License-Identifier: BSD-2-Clause
fn main() {
    let header = "../../protocol/errors.h";
    println!("cargo:rerun-if-changed={header}");
    let source = std::fs::read_to_string(header).expect("protocol ERROR header");
    let mut bindings = String::new();
    let mut count = 0;
    for line in source.lines() {
        let words: Vec<_> = line.split_whitespace().collect();
        if words.first() != Some(&"#define")
            || !words.get(1).is_some_and(|s| s.starts_with("OPGPU_E_"))
        {
            continue;
        }
        assert_eq!(words.len(), 3, "literal protocol ERROR definition");
        let value: u32 = words[2].parse().expect("u32 protocol ERROR value");
        bindings.push_str(&format!("pub const {}: u32 = {value};\n", &words[1][6..]));
        count += 1;
    }
    assert_eq!(count, 6, "complete v1 ERROR catalogue");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("errors.rs"), bindings).unwrap();
    let header = "../../protocol/input.h";
    println!("cargo:rerun-if-changed={header}");
    let source = std::fs::read_to_string(header).expect("protocol input header");
    let mut bindings = String::new();
    let mut count = 0;
    for line in source.lines() {
        let w: Vec<_> = line.split_whitespace().collect();
        if w.len() == 3 && w[0] == "#define" && w[1].starts_with("OPGPU_PAD_") {
            count += 1;
            let value: u32 = w[2].parse().expect("literal input wire constant");
            bindings.push_str(&format!("pub const {}: u32 = {value};\n", &w[1][10..]));
        }
    }
    assert_eq!(count, 6, "complete input revision-1 constants");
    std::fs::write(out.join("input.rs"), bindings).unwrap();
}
