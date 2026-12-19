type Counter {
    pub field remaining: Nat;
    pub method next() -> Int decreases self.remaining {
        match self.remaining {
            Nat.Zero {} => 0,
            Nat.Succ { previous: let n } => 1 + Counter { remaining: n }.next()
        }
    }
}
static main = Counter { remaining: Nat.Succ { previous: Nat.Zero {} } }.next();
