type Point { pub field x: Int; }
type Tagged <: Point { pub field label: Str; }
fn xOf(p: Point) -> Int { p.x }
static point = Tagged { x: 7, label: "east" };
static proof: xOf(point) ~= 7 = Id.refl(7);
fn read(erased valid: xOf(point) ~= 7) -> Int { xOf(point) }
static main = read(proof);
