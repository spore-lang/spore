//! Inventory of checked definitions. No user code runs during an audit.
use super::*;
use serde::Serialize;
use sporec_diagnostics::SourceSpan;
use sporec_parser::Source;
use sporec_typeck::core::{Image, TrustSite};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Serialize)]
pub struct Audit {
    pub entry: Option<String>,
    pub target: Option<String>,
    pub platform: Option<String>,
    pub provider_source: Option<String>,
    pub required_capabilities: Vec<String>,
    pub axioms: Vec<Declaration>,
    pub externs: Vec<Declaration>,
    pub host_operations: Vec<Declaration>,
    pub primitives: Vec<String>,
    pub unresolved: usize,
}

#[derive(Serialize)]
pub struct Declaration {
    pub name: String,
    pub signature: String,
    pub location: SourceSpan,
    pub implicit: bool,
    pub logical: Option<bool>,
    pub runtime: Option<bool>,
    pub path: Vec<String>,
    pub provider: Option<String>,
}

struct Reach {
    parents: BTreeMap<String, String>,
    runtime: BTreeSet<String>,
}

impl Reach {
    fn declaration(&self, name: &str, site: &TrustSite, source: &SourceFile) -> Declaration {
        let mut path = Vec::new();
        let mut cursor = name;
        while let Some(parent) = self.parents.get(cursor) {
            path.push(cursor.to_owned());
            cursor = parent;
        }
        path.reverse();
        let known = !self.parents.is_empty();
        Declaration {
            name: name.to_owned(),
            signature: site.ty.to_string(),
            location: source.span(site.span.start..site.span.end),
            implicit: site.source == Source::Ordinary,
            logical: known.then_some(!path.is_empty()),
            runtime: known.then_some(self.runtime.contains(name)),
            path,
            provider: None,
        }
    }
}

impl Audit {
    fn collect(image: &Image, sources: &[SourceFile], root: &str, app: Option<&Checked>) -> Self {
        let root = sporec_exec::entry_name(image, root);
        let entry = image
            .definitions
            .contains_key(root)
            .then(|| root.to_owned());
        let reach = Reach {
            parents: entry
                .as_ref()
                .map(|n| image.dependency_paths(n))
                .unwrap_or_default(),
            runtime: entry
                .as_ref()
                .map(|n| image.runtime_globals(n))
                .unwrap_or_default(),
        };
        let profile = app.and_then(|a| a.provider.as_deref());
        let mut audit = Audit {
            entry,
            target: app.map(|a| a.origin.target.clone()),
            platform: app.map(|a| format!("{}@{}", a.origin.package, a.origin.version)),
            provider_source: profile.map(|p| p.source.clone()),
            primitives: sporec_typeck::primitive_names()
                .into_iter()
                .filter(|n| reach.parents.contains_key(n) || reach.runtime.contains(n))
                .collect(),
            ..Self::default()
        };
        for (q, site) in &image.trust {
            let mut d = reach.declaration(q, site, &sources[site.file]);
            if site.source == Source::Axiom {
                audit.axioms.push(d);
            } else if profile.is_some() {
                d.name = provider::WRITE_SOME.into();
                if d.runtime == Some(true) {
                    audit
                        .required_capabilities
                        .push(console::STDOUT_CAPABILITY.into());
                }
                audit.host_operations.push(d);
            } else {
                audit.externs.push(d);
            }
        }
        if let Some(p) = profile {
            for (name, site) in &p.sites {
                let mut d = reach.declaration(name, site, &p.declarations);
                let field = name.rsplit('.').next().unwrap();
                d.provider = Some(format!("provider.{}.{field}", p.factory));
                audit.externs.push(d);
            }
        } else {
            audit.unresolved = audit.externs.len();
        }
        audit
    }
}

impl crate::CheckedFiles {
    pub fn audit(&self) -> Audit {
        Audit::collect(&self.image, &self.sources, &self.entry(), None)
    }
}

impl Checked {
    pub fn audit(&self) -> Audit {
        Audit::collect(
            self.checked.image(),
            &self.sources,
            platform::CONNECTION,
            Some(self),
        )
    }

    /// Check the actual CLI provider's ABI before claiming any binding.
    pub fn audit_linked<S>(&self, bindings: &Bindings<S>) -> Result<Audit, String> {
        bindings.validate(&self.checked)?;
        let mut report = self.audit();
        if !self.has_provider() {
            for d in &mut report.externs {
                let field = d.name.rsplit('.').next().unwrap();
                d.provider = Some(format!("{}.{field}", self.origin.target));
            }
            report.unresolved = 0;
        }
        Ok(report)
    }
}
