import native;
import os;

type Exports { pub field run: () ~> Int; }

fn connect(app: (() ~> List[os.Byte]) ~> Int) -> Exports {
    Exports { run: () => app(native.read) }
}
