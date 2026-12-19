fn seen(log: Ref[Int], n: Int) ~> Bool {
    Ref.set(log, Ref.get(log) * 10 + n);
    n > 1
}

fn main() ~> (: Int, : Int, : Int) {
    let direct = Ref.new(0);
    if (seen(direct, 1), seen(direct, 2)) { () } else { () };
    let strict = Ref.new(0);
    let pair = (seen(strict, 1), seen(strict, 2));
    if pair { () } else { () };
    let shared = Ref.new(0);
    match (seen(shared, 1), seen(shared, 2)) {
        (Bool.True {}, _) => (),
        (Bool.False {}, Bool.True {}) => (),
        _ => (),
    };
    (Ref.get(direct), Ref.get(strict), Ref.get(shared))
}
