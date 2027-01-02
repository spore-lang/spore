cyclic type Node {
    pub field value: Int;
    pub field next: Node;
}

cyclic type CallbackNode {
    pub field value: Int;
    pub field get: () -> Int;
    pub field next: CallbackNode;
}

fn sum_steps(n: Node, steps: Nat) -> Int {
    match steps {
        Nat.Zero {} => 0,
        Nat.Succ { previous: let k } => n.value + sum_steps(n.next, k),
    }
}

fn step_four() -> Nat {
    let one = Nat.Succ { previous: Nat.Zero {} };
    let two = Nat.Succ { previous: one };
    let three = Nat.Succ { previous: two };
    Nat.Succ { previous: three }
}

fn main() -> Int {
    let total = rec {
        let a = Node { value: 10, next: b };
        let b = Node { value: 11, next: a };
        sum_steps(a, step_four())
    };
    let cb = rec {
        let read: () -> Int = () => cell.value;
        let cell = CallbackNode { value: 0, get: read, next: cell };
        cell
    };
    total + cb.get()
}
