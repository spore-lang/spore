mod observation;

fn main() -> std::io::Result<()> {
    observation::run(|image, name| sporec_interp::run(image, name).map(Some))
}
