mod launcher;

fn main() -> std::io::Result<()> {
    launcher::run("spore", &["x"])
}
