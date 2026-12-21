mod observation;

fn main() -> std::io::Result<()> {
    observation::run(sporec_codegen::run)
}
