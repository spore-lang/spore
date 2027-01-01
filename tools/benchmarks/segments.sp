# Advance a polyline by one segment. The old endpoint is shared with the new one.
type Point {
    pub field x: Int;
    pub field y: Int;
}

type Segment {
    pub field start: Point;
    pub field end: Point;
}

fn translate(p: Point, delta: Point) -> Point {
    Point { x: p.x + delta.x, y: p.y + delta.y }
}

fn advance(s: Segment, delta: Point) -> Segment {
    Segment { start: s.end, end: translate(s.end, delta) }
}

fn trace(s: Segment, delta: Point, left: Int) ~> Segment {
    if left == 0 { s } else { trace(advance(s, delta), delta, left - 1) }
}

fn main() ~> (: Int, : Int, : Int, : Int) {
    let origin = Point { x: 0, y: 0 };
    let first = Segment { start: origin, end: Point { x: 3, y: 4 } };
    let last = trace(first, Point { x: 2, y: -1 }, 40000);
    (last.start.x, last.start.y, last.end.x, last.end.y)
}
