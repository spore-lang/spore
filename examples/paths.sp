fn shift(n: Int) -> Int { n + 1 }
fn raise(p: Path[Int, 8, 8]) -> Int { (@i => shift(p@i))@1 }
static main = raise(Path.refl(8));
