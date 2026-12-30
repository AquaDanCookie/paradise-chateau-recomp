//! Gives the Windows program its icon and version details.
fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    let mut r = winresource::WindowsResource::new();
    r.set_icon("../../assets/icon.ico")
        .set("ProductName", "Paradise Chateau")
        .set("FileDescription", "Paradise Chateau");
    if let Err(e) = r.compile() {
        println!("cargo:warning=no program icon: {e}");
    }
}
