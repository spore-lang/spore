fn twice[p: Purity](tick: () -[p]-> Int) -[p]-> Int {
    tick() + tick()
}

fn main() ~> Int {
    let counter = Ref.new(10);
    twice(() => {
        let n = Ref.get(counter) + 1;
        Ref.set(counter, n);
        n
    })
}
