import task;

## A pull either ends the stream or returns one element and the next cursor.
pub type@<w> Step[S: Type@<w>, A: Type@<w>] {
    cases {
        case End;
        case Yield { pub field value: A; pub field rest: S; }
    }
}

## A reusable plan. Copying it does not duplicate an underlying resource.
pub type@<u, v, w> Stream[R: Type@<u>, P: R -> Type@<v>, S: Type@<w>, A: Type@<w>] {
    pub field initial: S;
    pub field pull: S -> task.Task[R, P, Step[S, A]];
}

type@<w> Cursor[S: Type@<w>, B: Type@<w>] {
    pub field total: B;
    cases {
        case Open { pub field state: S; }
        case Finished;
    }
}

## Fold up to n elements. End stops all subsequent pulls, even with fuel left.
pub fn@<u, v, w> fold[R: Type@<u>, P: R -> Type@<v>, S: Type@<w>, A: Type@<w>, B: Type@<w>](
    source: Stream[R, P, S, A], n: Nat, initial: B, combine: (B, A) -> B,
) -> task.Task[R, P, B] {
    let start = Cursor[S, B].Open { total: initial, state: source.initial };
    let plan = Nat.inductor(
        _ => task.Task[R, P, Cursor[S, B]],
        task.Task.done[R, P, Cursor[S, B]](start),
        (_, previous) => task.Task.bind[R, P, Cursor[S, B], Cursor[S, B]](
            previous,
            cursor => match cursor {
                Cursor[S, B].Finished { ... } => task.Task.done[R, P, Cursor[S, B]](cursor),
                Cursor[S, B].Open { total: let acc, state: let s } =>
                    task.Task.map[R, P, Step[S, A], Cursor[S, B]](source.pull(s),
                        item => match item {
                            Step[S, A].End {} => Cursor[S, B].Finished { total: acc },
                            Step[S, A].Yield { value: let x, rest: let next } =>
                                Cursor[S, B].Open { total: combine(acc, x), state: next },
                        }
                    ),
            },
        ),
        n,
    );
    task.Task.map[R, P, Cursor[S, B], B](plan, cursor => cursor.total)
}

fn@<w> reverse[A: Type@<w>](xs: List[A], acc: List[A]) -> List[A] {
    match xs {
        List[A].Empty {} => acc,
        List[A].Item { value: let x, rest: let rest } =>
            reverse[A](rest, List[A].Item { value: x, rest: acc }),
    }
}

## Collect a prefix in source order without pulling the next element.
pub fn@<u, v, w> take[R: Type@<u>, P: R -> Type@<v>, S: Type@<w>, A: Type@<w>](
    source: Stream[R, P, S, A], n: Nat,
) -> task.Task[R, P, List[A]] {
    let plan = fold[R, P, S, A, List[A]](source, n, [], (acc, x) => List[A].Item { value: x, rest: acc });
    task.Task.map[R, P, List[A], List[A]](plan, xs => reverse[A](xs, []))
}
