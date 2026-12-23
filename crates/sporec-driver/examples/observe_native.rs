//! Observe each requested binding in a fresh managed executable, never the VM.
mod native;
mod observation;

fn main() -> std::io::Result<()> {
    observation::run(|image, name| {
        let program = sporec_codegen::aot::standalone(image, name, sporec_driver::Host::Pure)?;
        native::execute(program)
            .map(Some)
            .map_err(|e| e.to_string())
    })
}
