//! The browser target shares closure conversion, layout and the runtime service
//! table with native builds. Resolve labels here, before embedding the program.
use super::{Function, Inst, Program};
use spore_rt::Result;
use spore_rt::aot::{
    self, Entry,
    web::{Image, Op},
};

impl Program {
    /// Only the same-build browser runtime consumes these bytes.
    pub fn web(mut self) -> Result<Vec<u8>> {
        if !matches!(
            self.data.entry,
            Entry::Basic {
                read: true,
                terminal: false,
                exec: None
            }
        ) {
            return Err("expected a basic-cli project with standard input only".into());
        }
        let mut functions = Vec::with_capacity(self.functions.len());
        for function in self.functions {
            self.data.functions.push(aot::Function {
                offset: functions.len(),
                slots: function.slots as usize,
            });
            functions.push(assemble(function));
        }
        aot::encode(&Image {
            data: self.data,
            functions,
        })
    }
}

fn assemble(function: Function) -> Vec<Op> {
    let mut positions = vec![0; function.labels as usize];
    let mut pc = 0;
    for inst in &function.body {
        match inst {
            Inst::Label(id) => positions[*id as usize] = pc,
            _ => pc += 1,
        }
    }
    let target = |id: u32| positions[id as usize];
    let mut code = Vec::with_capacity(pc);
    for inst in function.body {
        match inst {
            Inst::Label(_) => {}
            Inst::Call(api, inputs, fail) => code.push(Op::Call(api, inputs, fail.map(target))),
            Inst::Jump(id) => code.push(Op::Jump(target(id))),
        }
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;
    use aot::Api;

    #[test]
    fn jumps_and_pattern_failures_count_only_executable_steps() {
        let mut f = Function::default();
        let failed = f.label();
        let end = f.label();
        f.test(Api::IsBool, [1, 1, 0], failed);
        f.body.push(Inst::Jump(end));
        f.body.push(Inst::Label(failed));
        f.call(Api::Bool, 1, 0, 0);
        f.body.push(Inst::Label(end));
        f.call(Api::Return, 1, 0, 0);
        assert!(matches!(
            assemble(f).as_slice(),
            [
                Op::Call(Api::IsBool, [1, 1, 0], Some(2)),
                Op::Jump(3),
                Op::Call(Api::Bool, [1, 0, 0], None),
                Op::Call(Api::Return, [1, 0, 0], None),
            ]
        ));
    }
}
