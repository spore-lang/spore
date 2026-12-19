import native;

pub type Exit {
    cases {
        case Success;
        case Failure;
        case Usage;
    }
}

pub type WriteResult {
    cases {
        case Written;
        case Failed { pub field code: Int; }
    }
}

pub static App = List[Str] ~> Exit;

pub fn print(text: Str) ~> WriteResult {
    let status = native.stdout_write(text);
    if status == 0 {
        WriteResult.Written {}
    } else {
        WriteResult.Failed { code: status }
    }
}
