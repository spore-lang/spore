import native;

pub type Exit {
    cases {
        Success;
        Failure;
        Usage;
    }
}

pub type WriteResult {
    cases {
        Written;
        Failed { pub field code: Int; }
    }
}

pub open static App = List[Str] ~> Exit;

pub fn print(text: Str) ~> WriteResult {
    let status = native.stdout_write(text);
    if status == 0 {
        WriteResult.Written {}
    } else {
        WriteResult.Failed { code: status }
    }
}
