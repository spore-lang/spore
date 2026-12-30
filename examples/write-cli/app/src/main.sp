import cli;

fn main() ~> Int {
    if cli.write("Hi, 孢子!\n") { 0 } else { 1 }
}
