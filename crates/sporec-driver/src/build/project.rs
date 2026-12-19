//! Private source-level boundary between the package manager and the compiler.
use serde::Deserialize;
use sporec_typeck::platform::{self, Assembly};
use std::{collections::BTreeMap, rc::Rc};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Project {
    names: Vec<String>,
    sources: Vec<String>,
    imports: Vec<BTreeMap<String, String>>,
    entry: String,
    adapter: String,
    host: String,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct Permissions {
    read_argv: bool,
    terminal: bool,
    exec_argv: Option<(usize, String)>,
}

impl Project {
    pub(super) fn compile(self, grants: Permissions) -> Result<String, String> {
        if self.names.len() != self.sources.len() {
            return Err("invalid basic-cli snapshot".into());
        }
        let modules = self
            .sources
            .iter()
            .map(|s| sporec_parser::parse(s).map_err(|e| format!("{e:?}")))
            .collect::<Result<Vec<_>, _>>()?;
        let assembly = Assembly {
            imports: self.imports.into_iter().map(Rc::new).collect(),
            entry: self.entry,
            adapter: self.adapter,
            host: self.host,
        };
        let (checked, _) = platform::check(&self.names, &modules, assembly)
            .map_err(|e| format!("{}: {}", e.code, e.message))?;
        sporec_codegen::aot::basic_cli(checked, grants.read_argv, grants.terminal, grants.exec_argv)
    }
}
