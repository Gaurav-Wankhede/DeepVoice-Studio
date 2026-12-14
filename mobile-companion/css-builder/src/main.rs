fn main() {
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let ui = manifest.join("../ui");
    let css = gustcss::build(ui.join("input.css"), &ui, gustcss::Output::Minified)
        .expect("compile Tailwind utility CSS");
    css.rerun_if_changed();
    std::fs::write(ui.join("output.css"), css.css).expect("write compiled CSS");
}
