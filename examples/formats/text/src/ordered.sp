import text;

## Keep declaration order separate from the sorted order used for review digests.
pub type Entry[A: Type] {
    pub field key: text.Text;
    pub field value: A;
}

pub type Lookup[A: Type] {
    cases {
        case Missing;
        case Found { pub field value: A; }
    }
}

pub fn get[A: Type](entries: List[Entry[A]], key: text.Text) -> Lookup[A] {
    match entries {
        List.Empty {} => Lookup[A].Missing {},
        List.Item { value: let item, rest: let tail } => if text.compare(item.key, key) == 0 {
            Lookup[A].Found { value: item.value }
        } else { get[A](tail, key) },
    }
}

## Replacing a value does not move the key. New keys go at the end.
pub fn set[A: Type](entries: List[Entry[A]], item: Entry[A]) -> List[Entry[A]] {
    match entries {
        List.Empty {} => [item],
        List.Item { value: let old, rest: let tail } => if text.compare(old.key, item.key) == 0 {
            List[Entry[A]].Item { value: item, rest: tail }
        } else { List[Entry[A]].Item { value: old, rest: set[A](tail, item) } },
    }
}

fn insert[A: Type](x: Entry[A], xs: List[Entry[A]]) -> List[Entry[A]] {
    match xs {
        List.Empty {} => [x],
        List.Item { value: let y, rest: let tail } => if text.compare(x.key, y.key) <= 0 {
            List[Entry[A]].Item { value: x, rest: xs }
        } else { List[Entry[A]].Item { value: y, rest: insert[A](x, tail) } },
    }
}

pub fn sorted[A: Type](entries: List[Entry[A]]) -> List[Entry[A]] {
    List.fold_right[Entry[A], List[Entry[A]]](insert[A], [], entries)
}
