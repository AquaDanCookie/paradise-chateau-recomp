//! Parses every file in a pack and reports anything the readers cannot handle.
use pc_format::*;
fn main() {
    let p = Pack::open(std::path::Path::new(&std::env::args().nth(1).expect("pack path"))).unwrap();
    let (mut ok, mut bad) = (0, 0);
    let mut kinds = std::collections::BTreeMap::<String, usize>::new();
    for n in p.names() {
        let b = p.get(n).unwrap();
        *kinds.entry(n.rsplit('.').next().unwrap().into()).or_default() += 1;
        let r = if b.starts_with(b"RSRC") || b.starts_with(b"RSCC") {
            rsrc::parse(b).map(|_| ())
        } else if b.starts_with(b"GDSC") {
            gdc::parse(b).map(|_| ())
        } else {
            continue;
        };
        match r {
            Ok(()) => ok += 1,
            Err(e) => {
                bad += 1;
                if bad < 20 {
                    println!("{n}: {e}")
                }
            }
        }
    }
    println!("ok {ok}, bad {bad}, {kinds:?}");
}
