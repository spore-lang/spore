import os;
fn main(fs: os.FileRead) ~> Bool {
    match os.open_dir(fs, ".") {
        os.Result[os.Directory].Ok { ... } => true,
        os.Result[os.Directory].Err { ... } => false
    }
}
