//! Collects every `N::name` used in the runtime and turns it into a constant, so that
//! dispatch on interned names compiles to integer matches.
use std::{collections::BTreeSet, env, fs, path::Path};

fn scan(dir: &Path, out: &mut BTreeSet<String>) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            scan(&p, out);
            continue;
        }
        if p.extension().is_none_or(|x| x != "rs") {
            continue;
        }
        let s = fs::read_to_string(&p).unwrap();
        for (i, _) in s.match_indices("N::") {
            if s[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let n: String = s[i + 3..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            if !n.is_empty() {
                out.insert(n);
            }
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=src");
    let mut names = BTreeSet::new();
    scan(Path::new("src"), &mut names);
    let mut s = String::from("#[allow(non_upper_case_globals, non_snake_case)]\npub mod N {\n    use super::Name;\n    pub const EMPTY: Name = Name(0);\n");
    let mut t = String::from("pub static BUILTIN_NAMES: &[&str] = &[\"\",\n");
    names.remove("EMPTY");
    for (i, n) in names.iter().enumerate() {
        // A trailing underscore marks a name that would otherwise be a Rust keyword.
        s += &format!("    pub const {n}: Name = Name({});\n", i + 1);
        let plain = n
            .strip_suffix('_')
            .filter(|p| matches!(*p, "loop" | "type" | "match" | "move" | "ref" | "in" | "typeof"))
            .unwrap_or(n);
        t += &format!("{plain:?},\n");
    }
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("names.rs"), format!("{s}}}\n{t}];\n")).unwrap();
}
