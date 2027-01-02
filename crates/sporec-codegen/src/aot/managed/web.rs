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
                output_file: false,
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

    fn basic(read: bool, terminal: bool, exec: Option<(usize, String)>) -> Entry {
        Entry::Basic {
            read,
            output_file: false,
            terminal,
            exec,
        }
    }

    fn data(entry: Entry) -> aot::Data {
        aot::Data {
            entry,
            strings: vec!["hello".into()],
            keys: vec![],
            view: Default::default(),
            functions: vec![],
            byte_arrays: vec![],
        }
    }

    #[test]
    fn packing_preserves_function_order_frame_sizes_and_shared_strings() {
        let mut root = Function::default();
        let result = root.slot();
        root.call(Api::Global, result, 1, 0);
        root.call(Api::Return, result, 0, 0);
        let mut child = Function::default();
        let text = child.slot();
        let copy = child.slot();
        child.call(Api::Text, text, 0, 0);
        child.call(Api::Copy, copy, text, 0);
        child.call(Api::Return, copy, 0, 0);
        let program = Program {
            data: data(basic(true, false, None)),
            functions: vec![root, child],
        };
        let mut expected = data(basic(true, false, None));
        expected.functions = vec![
            aot::Function {
                offset: 0,
                slots: 1,
            },
            aot::Function {
                offset: 1,
                slots: 2,
            },
        ];
        let image = Image {
            data: expected,
            functions: vec![
                vec![
                    Op::Call(Api::Global, [0, 1, 0], None),
                    Op::Call(Api::Return, [0, 0, 0], None),
                ],
                vec![
                    Op::Call(Api::Text, [0, 0, 0], None),
                    Op::Call(Api::Copy, [1, 0, 0], None),
                    Op::Call(Api::Return, [1, 0, 0], None),
                ],
            ],
        };
        assert_eq!(program.web().unwrap(), aot::encode(&image).unwrap());
    }

    #[test]
    fn packing_rejects_other_host_contracts() {
        for entry in [
            Entry::Script(aot::Script::Value),
            Entry::Console,
            Entry::Basic {
                read: true,
                output_file: true,
                terminal: false,
                exec: None,
            },
            basic(false, false, None),
            basic(true, true, None),
            basic(true, false, Some((0, "exec".into()))),
        ] {
            let program = Program {
                data: data(entry),
                functions: vec![],
            };
            assert!(program.web().is_err());
        }
    }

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
